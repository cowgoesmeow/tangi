---
title: Change a price without breaking checkout
description: Find the callers, pin the behavior, and ship a debuggable package without bundling the original source.
---

A seller wants to waive delivery on orders of **at least** 5,000 cents. The cart already has a price calculator. Do you change it, or add an exception in the checkout screen? Start where both the receipt and the screen get their total. Otherwise they can disagree at exactly 5,000 cents.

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

One row below, one on the boundary and one above catch a change from `>=` to `>`. The expected array is a small **inline snapshot**: a reviewer sees what changed without opening a separate file. For a rule that should always hold, try the [todo validation tests](https://github.com/cowgoesmeow/tangi/blob/v0.42.0/examples/todo-app/src/validation.test.tg). They check a property over a fixed set of inputs: normalizing an already normalized task must leave it unchanged. That’s a repeatable sample, not a proof over all strings.

## Find the people relying on that rule

Run this while the package still checks. In a larger store, modules that import the calculator indirectly through another file also show up.

```sh
tangi impact src/delivery.tg
tangi inspect src/delivery.tg --symbol delivery --json
tangi docs Array.map --limit 2
```

The first command follows dependencies across the package. A receipt export on that list means “check this caller,” not “the public API broke.” The second narrows the review to one declaration and its local uses. The third looks up the signature in your installed compiler, even offline. None runs the application. In an unfamiliar checkout, read the suggested test commands and host settings before running them.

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
