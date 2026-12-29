---
title: Refund a discounted invoice
description: Generate refund histories and shrink an overpayment to a small regression case.
---

Support refunds two items on separate days. Each refund is below the invoice total, yet together they pay the customer more than the store collected. The original test had only one request.

## Make a prediction without copying the loop

A 1,100-cent basket gets a 200-cent coupon and then up to 100 cents of store credit. Only 800 cents came from the card. The contract here is to refund **card money only**. Credit restoration belongs to a separate ledger.

For any list of nonnegative requests, the total returned should be the smaller of the cash collected and the sum requested. That gives us a second way to calculate the answer: the implementation tracks remaining cash one request at a time; the test totals the requests first.

```tg title="refunds.test.tg"
fn collected(subtotal: number, coupon: number, credit: number): number {
    const sale = Number.clamp(subtotal - coupon, 0, subtotal)
    Number.clamp(sale - credit, 0, sale)
}

fn refunded(paid: number, requests: Array<number>): number {
    const remaining = requests |> Array.reduce((left, ask) =>
        left - Number.clamp(ask, 0, left), paid)
    paid - remaining
}

test "refunds share one card balance" {
    const paid = collected(1100, 200, 100)
    assert paid == 800
    assert refunded(paid, [600]) == 600
    Property.arrays(17, 200, (xs) => {
        const requests = xs |> Array.map((x) => Math.abs(x))
        const expected = Number.clamp(Array.sum(requests), 0, paid)
        refunded(paid, requests) == expected
    })
}

test "a coupon larger than the basket never creates cash" {
    Property.integers(23, 200, (n) => {
        const basket = Math.abs(n)
        collected(basket, 200, 100) == Number.clamp(basket - 300, 0, basket)
    })
}
```

```sh
tangi test refunds.test.tg
```

Both tests should pass. The array generator starts with no requests. It then varies lengths and signed values. Taking absolute values models positive requests and zero without silently skipping cases. The integer test checks that applying two fixed discounts has the same cash effect as subtracting their sum once. This would be the wrong rule for two percentage discounts.

## Give every request a fresh budget

Replace `Number.clamp(ask, 0, left)` with `Number.clamp(ask, 0, paid)`. The single 600-cent refund still works. Run again and find the seed, original array and smaller failing input. Replay with seed 17 and the same count. Shrinking runs the callback repeatedly, so keep real payment calls out of it.

Read the smaller array as requests, ignoring signs. You don’t need the exact generated values to explain the bug. Take `[800, 1]`: the first request drains the card, the second pushes the remaining balance to −1. Restore `left` and add `assert refunded(paid, [800, 1]) == 800` beside the single-refund test. Now the incident stays covered even if you change seeds.

## Check the same incident in TypeScript

A support tool written in TypeScript can compute the total without reproducing the remaining-balance loop. Use an independent calculation like this when checking receipts exported by the application. This one assumes the same nonnegative integer requests.

```ts title="receipt.ts"
function expectedRefund(paid: number, requests: number[]) {
  const requested = requests.reduce((sum, amount) => sum + amount, 0);
  return Math.min(paid, requested);
}
console.log(expectedRefund(800, [600, 300]), expectedRefund(800, [800, 1]));
```

Run `bun receipt.ts`. Both histories print 800. The second returned just one cent too much in the broken loop, which makes it a good case to keep.

## What this misses

Two identical 100-cent requests might represent two returned items or one message delivered twice. A list of amounts can’t tell you which. Give the operation an identity and [explore the order in which events arrive](/correctness/webhooks/).
