---
title: Review an agent’s pricing rewrite
description: Separate a safe refactor from an accidental change to the merchant discount policy.
---

A merchant offers a 500-cent welcome credit and a seasonal coupon. Only the better offer applies. An agent simplifies the branches. The usual tests still pass: new customer without a coupon, returning customer with one. Then someone uses both offers and gets a smaller bill.

## Freeze the agreement

Save the reviewed version as `trusted.tg`. The support team’s guarantee is deliberately broad: nobody pays more than the subtotal or receives a negative charge. Whether credits stack is an existing business decision, not something those bounds express.

```tg title="trusted.tg"
export fn quote(subtotal: number, coupon: number, newcomer: boolean): number {
    if newcomer && coupon < 500 {
        if subtotal < 500 { 0 } else { subtotal - 500 }
    } else { subtotal - coupon }
}

fn valid(subtotal: number, coupon: number, newcomer: boolean): boolean {
    subtotal >= 0 && coupon >= 0 && coupon <= subtotal
}

fn bounded(subtotal: number, coupon: number, newcomer: boolean, due: number): boolean {
    due >= 0 && due <= subtotal
}
```

Use a local [Z3 installation](/correctness/escrow/). For this exercise, copy `trusted.tg` to `candidate.tg`. In real CI, fetch the reviewed file from a protected revision into a read-only location outside the agent’s checkout. Keep the executable, solver and command under reviewer control too.

## Try the tempting rewrite

Replace only the body of `quote` in the candidate with this expression. It applies the welcome credit **after** the coupon.

```tg
if newcomer {
    if subtotal - coupon < 500 { 0 } else { subtotal - coupon - 500 }
} else { subtotal - coupon }
```

```sh
tangi prove candidate.tg quote --requires valid --ensures bounded
tangi prove candidate.tg quote --requires valid --ensures bounded --against trusted.tg --json
```

The first command reports `proved`. The second exits unsuccessfully with `counterexample`. Both answers are correct. A 2,000-cent basket with a 300-cent coupon costs a newcomer 1,500 under the old policy and 1,200 under the rewrite. Both totals lie between zero and 2,000. Your solver may find an even smaller basket.

Read `inputs`, `baselineResult` and `result` together. Give the agent a specific instruction: “Keep the better offer, never stack them. Change only the implementation. Preserve this failing basket as a test.” The report’s `context` contains source; don’t publish it in a public CI log.

## Put the coupon branch first

Here’s the complete corrected `candidate.tg`. Only the implementation changed.

```tg title="candidate.tg"
export fn quote(subtotal: number, coupon: number, newcomer: boolean): number {
    if !newcomer || coupon >= 500 { subtotal - coupon }
    else if subtotal < 500 { 0 } else { subtotal - 500 }
}

fn valid(subtotal: number, coupon: number, newcomer: boolean): boolean {
    subtotal >= 0 && coupon >= 0 && coupon <= subtotal
}

fn bounded(subtotal: number, coupon: number, newcomer: boolean, due: number): boolean {
    due >= 0 && due <= subtotal
}
```

Run the comparison again. Expect `proved`: the bounds hold and the two answers agree for every admitted combination of signed 32-bit cents and the Boolean flag. Add this regression to `quote.test.tg` and run `tangi test quote.test.tg`:

```tg title="quote.test.tg"
import { quote } from "./candidate"

test "offers compete rather than stack" {
    assert quote(2000, 300, true) == 1500
    assert quote(2000, 700, true) == 1300
    assert quote(2000, 300, false) == 1700
    assert quote(200, 0, true) == 0
}
```

## Refuse a moving target

In the candidate only, narrow `valid` by adding `&& coupon == 0`. The comparison reports `specification_changed` instead of letting the agent exclude every difficult customer. Restore the original predicate. Require a successful exit and `status` equal to `proved`. Don’t automatically replace the baseline on failure.

If the merchant actually wants stacking, the old behavior is the wrong target. Review a new policy with concrete receipts first. And keep testing the code that decides whether someone is a newcomer: this proof takes the flag as given.

Next, [combine the checks at a reservation desk](/correctness/reservations/).
