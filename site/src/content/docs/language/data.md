---
title: Records and variants
---

Use records for fields that belong together, tuples for small positional groups, and variants for mutually exclusive states.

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
