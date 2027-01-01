---
title: Language tour
---

Tangi compiles `.tg` modules to TypeScript. These pairs implement the same behavior; the TypeScript is an alternative implementation, not code you must write alongside Tangi. Nothing here needs a runtime library.

## Functions and bindings

Named functions use `fn name(params): Return { body }`; return annotations are optional. A binding stays private to its module until marked `export`. The last expression in a block supplies its value. Use `const` for a binding that will not be reassigned and `let` for a reassigned local inside a function. Record and collection contents are mutable by default; use `readonly` deliberately when callers must not edit them. Closures use `=>`; match arms and function types keep `->`.

For example, `type Transform = (number) -> number` describes a function type, while `(value) => value + 1` creates a closure.

```tangi title="state.tg"
const freezeAt = 0

export fn state(celsius: number): string {
    if celsius < freezeAt { "ice" } else { "water" }
}
```

```ts title="state.ts"
const freezeAt = 0;

export function state(celsius: number): string {
  return celsius < freezeAt ? "ice" : "water";
}
```

Both return `"ice"` for `state(-5)` and `"water"` for `state(0)`. Tangi's `if` is an expression: both branches produce a value, and a value-producing `if` needs an `else`. TypeScript uses a ternary here; ordinary `if` statements work too, with explicit returns.

Open the [checkout example](/compare/#checkout) and compare the emitted TypeScript. A branch that computes a subtotal before returning a string gets a normal block with a return. A simple choice such as free or paid shipping stays a ternary. Inside a call or a lazy operation, an expression may still need a function wrapper to keep evaluation in the right place.

Tangi requires a boolean condition. TypeScript also permits truthiness checks on numbers and strings. In Tangi, write the comparison you mean rather than relying on `0` or `""` being falsy. See [condition diagnostics](/reference/cli/#condition-diagnostics).

## Pipeline order

Read `|>` from left to right: pass the readings to `Array.count` and count each positive value.

```tangi title="warm-hours.tg"
export fn warmHours(readings: Array<number>): number {
    readings |> Array.count((reading) => reading > 0)
}
```

```ts title="warm-hours.ts"
export function warmHours(readings: Array<number>): number {
  return readings.filter((reading) => reading > 0).length;
}
```

Both return `2` for `[0, 4, 8]`. The TypeScript example creates a filtered array. `Array.count` counts matches directly, as a loop or `reduce` would in TypeScript. Tangi's pipe also works with ordinary functions, inserting its input as the first argument by default. Use `_` to select another argument position, or [project fields from the pipe input](/language/data/#pipe-a-record).

## Name the inputs you use

A report carries more than its latest reading. Destructure the fields the calculation needs and rename `samples` locally so the public data format stays unchanged. The public function comes first; its helper has an explicit signature, so readers can follow the calculation before looking at the details.

```tangi title="latest.tg"
export type Report = { samples: Array<number>, fallback: number }

export fn latest({ samples: readings, fallback }: Report): number {
    lastOr(readings, fallback)
}

fn lastOr(readings: Array<number>, fallback: number): number {
    readings |> Array.reduce((_, reading) => reading, fallback)
}
```

```ts title="latest.ts"
export type Report = { samples: number[]; fallback: number };
export function latest({ samples: readings, fallback }: Report): number {
  return lastOr(readings, fallback);
}
function lastOr(readings: number[], fallback: number) {
  return readings.reduce((_, reading) => reading, fallback);
}
```

```ts title="main.ts"
import { latest } from "#tangi/latest";
console.log(latest({ samples: [8, 0], fallback: -1 }), latest({ samples: [], fallback: -1 }));
```

```text
0 -1
```

The reducer receives the accumulator first. Writing `_` keeps that position without creating a name you will never read. Removing it would bind `reading` to the accumulator instead. An empty array keeps the initial value. For a random-access array where you only need the last value, [read by index](/language/data/#read-a-position-safely) to avoid a full scan.

## Where next?

Continue with [records and variants](/language/data/) and [absence and failure](/language/errors/). Then build something complete: [checkout rules](/tutorials/checkout/) or a [readings report](/tutorials/readings/).
