---
title: Change a price without breaking checkout
description: Find the callers, pin the behavior, and ship a debuggable package without bundling the original source.
---

A seller wants to waive delivery on orders of **at least** 5,000 cents. The cart already has a price calculator. Do you change it, or add an exception in the checkout screen? Start where both the receipt and the screen get their total. Otherwise they can disagree at exactly 5,000 cents.

For a deeper investigation, [follow the correctness tutorials](/correctness/). They start with a missing transfer fee and end with two customers trying to book the last seat.

## Capture the boundary

In a [new project](/start/), run `bun install` and save this as `src/delivery.tg`. Keep money in integer cents. The caller has already checked that the subtotal is nonnegative.

```tangi title="delivery.tg"
export fn delivery(cents: number): number {
    if cents >= 5000 { 0 } else { 350 }
}

test "delivery changes exactly at the threshold" {
    const fees = [4999, 5000, 5001] |> map((amount) => delivery(amount))
    assert fees == [350, 0, 0]
}
```

```ts title="delivery.ts"
export function delivery(cents: number): number {
  return cents >= 5000 ? 0 : 350;
}
```

```ts title="main.ts"
import { delivery } from "#tangi/delivery";
console.log([4999, 5000, 5001].map(delivery).join(", "));
```

```text
350, 0, 0
```

One row below, one on the boundary and one above catch a change from `>=` to `>`. The expected array is a small **inline snapshot**: a reviewer sees what changed without opening a separate file. For a rule that should always hold, try the [todo validation tests](https://github.com/cowgoesmeow/tangi/blob/v0.44.0/examples/todo-app/src/validation.test.tg). They check a property over a fixed set of inputs: normalizing an already normalized task must leave it unchanged. That’s a repeatable sample, not a proof over all strings.

## What if the price goes negative?

A discount can exceed a small order. The checkout screen might catch it, but a batch import can call the same calculator directly. Put the assumptions where both paths meet. Keep invalid coupon submissions in the normal `Result` flow; a broken internal calculation is different. You want it to stop before anyone charges the card.

```tangi title="discount.tg"
export fn discounted(cents: number, credit: number): number {
    Contract.requires(cents >= 0 && credit >= 0, "negative input")
    const due = Number.clamp(cents - credit, 0, cents)
    Contract.invariant(due >= 0, "negative charge")
    Contract.ensures(due <= cents, "discount increased the price")
    due
}
```

```ts title="discount.ts"
export function discounted(cents: number, credit: number): number {
  if (!(cents >= 0 && credit >= 0)) throw new Error("negative input");
  const due = Math.min(Math.max(cents - credit, 0), cents);
  if (!(due >= 0)) throw new Error("negative charge");
  if (!(due <= cents)) throw new Error("discount increased the price");
  return due;
}
```

The caller owes the function valid inputs (`requires`). The function owes the caller a result no larger than the original price (`ensures`). The amount must stay nonnegative after _each_ adjustment (`invariant`). Add that check again after applying store credit or fees. These are explicit runtime checks, even in production. They don’t monitor later assignments or replace input validation.

Now try to break the calculation. Save the function in `src/discount.tg` and put this next to it in `src/discount.test.tg`:

```tg
import { discounted } from "./discount"

test "a credit cannot turn a small purchase into a payout" {
    Property.integers(17, 200, (n) => discounted(Math.abs(n), 500) >= 0)
}

test "applying store credits one at a time agrees with a single adjustment" {
    Property.arrays(17, 100, (xs) => {
        const credits = xs |> Array.map((x) => Math.abs(x))
        const remaining = credits |> Array.reduce((due, credit) => discounted(due, credit), 5000)
        remaining == discounted(5000, Array.sum(credits))
    })
}
```

The cart applies each credit as it arrives. The nightly importer combines them into a single adjustment. The same receipt must come out of both paths, including when the credits exceed 5,000 cents. That’s a business rule for fixed credits, not percentage discounts. [Try the reverse problem with partial refunds](/correctness/refunds/).

Run `tangi test src/discount.test.tg`. Then replace the clamp with `cents - credit` and run it again. The invariant fails. The runner reports the seed, failing case, original value and a smaller example. A zero-cent order and a 500-cent credit are enough to explain the bug. Keep that case as an ordinary regression test before restoring the clamp.

The first integer depends on the seed. The next five cases try −1, 0, 1 and both ends of the signed 16-bit range before drawing more numbers. The same seed replays the same inputs. Keep callbacks synchronous and deterministic: shrinking calls them again and won’t undo a charge or reset a database. Arrays start empty, then vary in size, so code that assumes a first element gets challenged right away. Passing samples aren’t proof; keep the exact 5,000-cent boundary test too.

## Can a retry undo a cancellation?

A reminder is queued when a customer cancels it. A retry already in flight arrives later. Testing cancellation and retry separately misses the only order that matters: **cancel, then retry**.

Use three states: queued (`0`), cancelled (`1`), and sent after cancellation (`2`). The two events are cancel (`0`) and retry (`1`). A retry on a live reminder keeps it live. A retry on a cancelled reminder must leave it cancelled.

```tg
fn deliver(state: number, event: number): number {
    if event == 0 { 1 } else if state == 1 { 1 } else { 0 }
}

fn safe(state: number): boolean { state != 2 }

test "a late resend cannot revive a cancelled reminder" {
    assert Model.explore(3, 2, 0, deliver, safe) == 2
    assert Model.replay(3, 2, 0, deliver, safe, [0, 1]) == 1
}
```

Why expect two states when we supplied three? The third represents the very mistake we want to rule out. Starting at queued, the explorer tries both events at each new state. Once it gets back to a known state, it already knows how that state behaves. That's why repeated retries don't require an arbitrary timeout.

Try changing `else if state == 1 { 1 }` to `else if state == 1 { 2 }`. Run `tangi test`. The shortest failing history is `actions=[0,1] state=2`. Paste the actions into `Model.replay` and run that assertion on its own to reproduce the bug without searching. Restore the guard and keep both checks: the replay documents the incident, and exploration covers other event orders.

This works because the next decision depends only on the current state and event. If retry attempts expire, give each remaining attempt a distinct state. Reading a clock, mutating a queue or hiding a retry counter in a closure breaks that assumption. Keep the real queue integration test too: passing this model says nothing about whether a provider actually honours a cancellation.

## Could any valid order go negative?

A few hundred generated receipts can expose a mistake. To ask whether **any** valid pair of integer amounts breaks the rule, isolate the calculation. Save this as `rules.tg`:

```tg
export fn charge(price: number, credit: number): number {
    if credit >= price { 0 } else { price - credit }
}

fn valid(price: number, credit: number): boolean {
    price >= 0 && credit >= 0
}

fn fair(price: number, credit: number, paid: number): boolean {
    paid >= 0 && paid <= price &&
        (paid == 0 || paid + credit == price) &&
        (paid != 0 || credit >= price)
}
```

The first two checks in `fair` keep the total between zero and the sticker price. They aren't enough: a bug that makes everything free would pass. The last two checks require every cent to be accounted for and forbid a free order unless the credit covers it.

Install [Z3](https://github.com/Z3Prover/z3/releases) locally so `z3 -version` works, then run:

```sh
tangi prove rules.tg charge --requires valid --ensures fair
```

Tangi checks that at least one order satisfies `valid`, then asks Z3 for an order that violates `fair`. Only a definitive “none exists” gives `proved`. Replace the first `{ 0 }` with `{ price - credit }` and try again. A counterexample includes actual prices, credit and the negative result. Keep it as a regression test. If you drop `--requires valid`, a negative price can also break the rule: validate inputs where they enter your app.

The proof covers **signed 32-bit integer inputs** (here, cents) and Boolean inputs. Intermediate sums and differences are exact, without 32-bit wrapping. Fractional prices, arbitrary JavaScript numbers, mutable state and provider behavior are outside the claim. You can also check [local calls](/correctness/withdrawal/) and [edits to records](/correctness/visibility/). Missing Z3, a timeout or unsupported code never counts as success. You can still build, test and run Tangi without Z3.

## How do I review an agent's rewrite?

A refactor should keep the same answers, even when your written rule leaves some choices open. A rule that says “never charge a negative amount” would happily accept an agent that made everything free.

Start with the working `rules.tg` above. Before the edit, put a reviewed copy somewhere the agent cannot change, such as a separate read-only CI input named `trusted.tg`. Ask the agent to replace the body of `charge` with `if price > credit { price - credit } else { 0 }`. Run the comparison from a trusted job:

```sh
tangi prove rules.tg charge --requires valid --ensures fair --against trusted.tg --json
```

The branches are reversed, yet every admitted order still costs the same. A `proved` result checks that equivalence **and** the guarantee. Try replacing the body with `0`. The counterexample gives you the inputs, the new `result` and the old `baselineResult`. Pass those values back to the agent rather than asking it to guess what went wrong.

If the agent edits `fair` instead, `specification_changed` stops the check before solving. The JSON context includes the three selected declarations and their line numbers, so you can point the agent to the implementation without sharing unrelated functions. Treat that report as source code.

Keep the compiler, command, predicate names and baseline under reviewer control. The comparison covers only the selected function on valid inputs. Still run integration tests. If the task really changes the business rule, review that change separately rather than refreshing the baseline to make a failing comparison pass.

## Find the people relying on that rule

Run this while the package still checks. In a larger store, modules that import the calculator indirectly through another file also show up.

```sh
tangi impact src/delivery.tg
tangi inspect src/delivery.tg --symbol delivery --json
tangi docs Array.map --limit 2
```

The first command follows dependencies across the package. A receipt export on that list means “check this caller,” not “the public API broke.” The second narrows the review to one declaration and its local uses. The third looks up the signature in your installed compiler, even offline. None runs the application. In an unfamiliar checkout, read the suggested test commands and host settings before running them.

## Can we roll back just the calculator?

Suppose the cart and the receipt deploy separately. You want to replace the TypeScript calculator without having to redeploy both callers if the new version goes wrong. Save the TypeScript example above as `src/delivery.ts` beside `src/delivery.tg` for this comparison only. With Node and a local TypeScript dependency installed, give the two files the same public name, `.`, so you compare what callers import.

```sh
tangi api snapshot --entry .=src/delivery.ts --output old.json
tangi api check old.json --entry .=src/delivery.tg --rollback --json
```

Both directions pass: either calculator accepts a number and returns a number. Now add `export fn freeDelivery(): number { 0 }` to the Tangi file and run the check again. Existing carts can still upgrade. But if a new receipt imports `freeDelivery`, the old package cannot serve it. Look for `direction: "rollback"` and `export: "freeDelivery"`. Without `--rollback` the same change passes.

Keep the receipt on `delivery` until the rollback window closes, or deploy and revert the two packages together. Remove the extra export and temporary TypeScript sibling before the normal build. For a published package, save the old snapshot before rebuilding and point both commands at the shipped declarations, for example `--entry .=dist/index.d.ts`. Repeat it for each public subpath. That catches a broken export even if the source still looks right. It won’t catch a change from `>=` to `>`. That’s why you keep the three prices in the test.

## Make sure the wrong call stays wrong

Put `const fee: number = "350"` in `negative/wrong-fee.tg`, outside `src` and `tests`. It’s deliberately invalid. If that assignment starts compiling, a type boundary has moved. The first command below should **pass** because it sees exactly E001; it never runs the file.

```sh
tangi test --expect-error E001 negative/wrong-fee.tg
tangi test src/delivery.tg --coverage --reporter json
tangi build src --emit js --out-dir dist
```

Coverage counts calls to named top-level functions in loaded modules. Calling `delivery` once can cover the function without testing both prices. Keep the table. Production builds leave out test blocks and `.test.tg` modules. Build the package together so you don’t replace a complete release with a single changed module.

## Debug the receipt without shipping the source

A JavaScript stack can point to the wrong comparison even without a copy of the calculator embedded in the map. Use `node --enable-source-maps` with the generated program. For a private debugging build where the original files won’t be available, run `TANGI_INLINE_SOURCES=1 tangi build src --emit js --out-dir debug-dist`. Keep that directory out of the public package. Source paths and generated code are still visible in ordinary builds; a bundler can also add original source back. Inspect the final archive.

If a public signature changes as well, [compare declarations and rehearse rollback](/tutorials/migration/) before switching the caller. A compatible signature can still charge the wrong fee. That’s why the three receipt amounts are part of the test.
