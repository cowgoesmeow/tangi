---
title: Records and variants
---

Use records for fields that belong together, tuples for small positional groups, and variants for mutually exclusive states.

Nullable data uses `T | null`, where null is a singleton value, not absence.
For example, `string | null` accepts text or null; `Option<string | null>` also
accepts `None`. `Some(null)` is present. Use [explicit conversions](/language/errors/)
when an external API intentionally treats null as missing.

## Project a field

Inside a collection callback, `.active` reads the current element's field without naming the element.

```floe title="stations.fl"
export type Station = {
    name: string,
    active: boolean,
}

export fn names(stations: Array<Station>): Array<string> {
    stations |> filter(.active) |> map(.name)
}
```

```ts title="stations.ts"
export type Station = {
  name: string;
  active: boolean;
};

export function names(stations: Array<Station>): Array<string> {
  return stations.filter((station) => station.active).map((station) => station.name);
}
```

Both return `["Bay"]` for `[{ name: "Bay", active: true }]` at the TypeScript boundary. Floe saves repeated callback parameters; TypeScript spells them out. A numeric `active` is rejected by both signatures. Within Floe, `type Station` creates a nominal record, constructed with `Station { name: "Bay", active: true }`; the TypeScript alias is structural. Use Floe's `typealias` when you deliberately want structural assignment.

For a single field and an outer value, `filter(.active && enabled)` checks both conditions. To compare two fields of the same element, name it explicitly: `filter((s) => s.active && s.name != "")`.

## Read a position safely

```floe title="reading.fl"
export fn reading(xs: Array<number>, index: number): number {
    match xs[index] {
        Some(value) -> value,
        None -> -1,
    }
}
```

```ts title="reading.ts"
export function reading(xs: number[], index: number): number {
  return xs[index] ?? -1;
}
```

Both preserve a reading of `0` and return `-1` for an absent index. Floe gives `xs[index]` the type `Option<number>` even without a TypeScript configuration. For a fixed tuple such as `("Bay", 0)`, `pair[1]` gives the number directly and `pair[2]` fails to compile. If the readings themselves can be absent, store each in a record so a missing row stays distinct from a missing reading.

## Search by value

[Try the bundle example](/playground/?example=bundles) with two lists of the same SKUs. `Array.indexOf` and `Array.contains` compare contents, so a newly constructed list can match one already in the catalog. The first matching position is `Some(index)`; a miss is `None`. Both searches skip holes in sparse JavaScript arrays, as does `Result.collect` when gathering successes or errors.

Arrays compare by length and entries. Two maps need the same keys and structurally equal values. Sets need the same members. Map keys and set members follow JavaScript membership rules, so object identity matters there; insertion order does not.

## Converting strings and iterables

Convert a string to Unicode code points before using an indexed mapper.

```floe title="labels.fl"
export fn labels(text: string): Array<string> {
    text |> String.toArray |> Array.from((ch, i) => `${i}:${ch}`)
}
```

```ts title="labels.ts"
export function labels(text: string): Array<string> {
  return Array.from(text, (ch, i) => `${i}:${ch}`);
}
```

Both return `["0:A", "1:𝄞"]` for `"A𝄞"`: code points, not UTF-16 code units or user-perceived grapheme clusters. Floe's `Array.from` mapper accepts an array and its zero-based index, so the string conversion is explicit. TypeScript's native `Array.from` also accepts strings and other iterables directly. For other iterables in Floe, convert them in a typed TypeScript adapter first.

Two other array contracts worth knowing: `Array.zip` stops at the shorter input; `Array.chunk` returns `[]` unless its size is a positive finite integer.

## Grouping and tuples

A comma between expressions creates a tuple. A comma inside an array stays part of that array.

```floe title="batches.fl"
export fn readings(): Array<number> { ([1, 2]) }
export fn batch(): (Array<number>, number) { ([1, 2], 3) }
```

```ts title="batches.ts"
export function readings(): Array<number> {
  return [1, 2];
}

export function batch(): [Array<number>, number] {
  return [[1, 2], 3];
}
```

`readings()` returns `[1, 2]`; `batch()` returns `[[1, 2], 3]`. Floe uses parentheses for tuple syntax, while TypeScript uses square brackets for both tuples and arrays. Both representations become JavaScript arrays; the distinction is in their static types. Commas nested inside records, matches or JSX text likewise do not create an outer Floe tuple.

## Infer a reducer's accumulator

The store example computes regular and discounted cart totals in one pass. A
tuple seed supplies both accumulator types, even though it follows the callback:

```floe title="cart.fl"
type CartItem = { price: number, discountedPrice: number, quantity: number }

export fn totals(items: Array<CartItem>): (number, number) {
    items |> Array.reduce((acc, item) => (
        acc[0] + item.price * item.quantity,
        acc[1] + item.discountedPrice * item.quantity,
    ), (0, 0))
}
```

```ts title="cart.ts"
type CartItem = { price: number; discountedPrice: number; quantity: number };

export function totals(items: CartItem[]): readonly [number, number] {
  return items.reduce<readonly [number, number]>(
    ([regular, discounted], item) => [
      regular + item.price * item.quantity,
      discounted + item.discountedPrice * item.quantity,
    ],
    [0, 0],
  );
}
```

Previously the piped form required `(acc: (number, number), item: CartItem) => ...`
to avoid “cannot infer a parameter type from bracket access”, while
`Array.reduce(items, callback, (0, 0))` inferred those types. Both forms, the
type-directed `items |> reduce(...)` form and an explicit `_` pipe hole now use the
seed before checking the callback. Existing annotations remain valid; a callback
returning a different shape or accessing an out-of-bounds tuple index is still an
error. This changes inference, not syntax or runtime evaluation order.

For `[{ price: 12, discountedPrice: 10, quantity: 2 }]`, `totals` returns `[24, 20]`;
an empty cart returns `[0, 0]`. Generated TypeScript preserves the readonly tuple
result instead of widening it to `number[]`; TypeScript consumers must not rely
on that accidental widening to mutate a Floe tuple. Inputs without a known
collection or seed shape can still need annotations.

## Pipe a record

`.name` in `map(.name)` means each item. `_.name` means the pipe input itself.

```floe title="reading-label.fl"
export type Reading = { station: { name: string }, value: number }

fn label(name: string, value: number): string {
    `${name}: ${value}°C`
}

export fn stationName(reading: Reading): string {
    reading |> _.station.name
}

export fn describe(reading: Reading): string {
    reading |> label(_.station.name, _.value)
}
```

```ts title="reading-label.ts"
export type Reading = { station: { name: string }; value: number };

function label(name: string, value: number): string {
  return `${name}: ${value}°C`;
}

export function stationName(reading: Reading): string {
  return reading.station.name;
}

export function describe(reading: Reading): string {
  return label(reading.station.name, reading.value);
}
```

For `{ station: { name: "Bay" }, value: -2 }`, the exports return `"Bay"` and `"Bay: -2°C"`. Explicit placeholders replace normal first-argument insertion. Floe evaluates the pipe input once even when several placeholders use it. Direct property access is simpler for this small TypeScript example; placeholders become useful when a record arrives at the end of a longer pipeline.

## Exhaustive matching

An array match must cover every length and every possible element. Pair `[]` with `[head, ..tail]` for the common empty/nonempty split. Starting the second pattern with two elements misses singletons. A literal head restricts the values it covers, and a guarded arm can fall through.

In a named variant pattern, use each declared label at most once. In `Packed { bags: count }`, `bags` is the public field and `count` is your local binding.

Instead of a boolean flag plus a potentially stale measurement, make only the online state carry a reading.

```floe title="sensor.fl"
export type Sensor = Offline | Online(number)

export fn freezing(sensor: Sensor): boolean {
    match sensor {
        Offline -> false,
        Online(value) -> value < 0,
    }
}

export const alert = freezing(Online(-2))
```

```ts title="sensor.ts"
export type Sensor = { __tag: "Offline" } | { __tag: "Online"; value: number };

export function freezing(sensor: Sensor): boolean {
  switch (sensor.__tag) {
    case "Offline":
      return false;
    case "Online":
      return sensor.value < 0;
    default: {
      const unreachable: never = sensor;
      return unreachable;
    }
  }
}

export const alert = freezing({ __tag: "Online", value: -2 });
```

Both export `alert` as `true`. Floe supplies constructors and checks match coverage. TypeScript can enforce the same coverage with a discriminated union and a `never` check; its tagged objects are written explicitly. Add a variant and both implementations need a new branch. If you only need presence or absence, use [Option](/language/errors/#optional-readings).

Use these shapes in the [readings tutorial](/tutorials/readings/), or model pricing decisions in [checkout](/tutorials/checkout/).
