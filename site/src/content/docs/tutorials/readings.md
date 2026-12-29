---
title: Build a sensor readings CLI
description: Validate temperature readings with Result, aggregate them with pipes, and call Tangi from Bun.
---

Build a command-line tool that accepts Celsius readings and reports their mean and how many reached 25 C. Reject the entire batch if any reading is invalid: silently dropping a broken sensor value would make the report misleading.

## 1. Create the project

Install the pinned compiler and Bun using [Get started](/start/), then create a folder under the directory containing your `mise.toml`:

```sh
tangi init sensor-readings
cd sensor-readings
bun install
```

Follow the [package import setup](/start/#package-imports) for this new project. The sensor's operating range is **-50 through 60 C, inclusive**. Empty input, blank arguments, nonnumeric text, infinities and out-of-range values are errors. Numeric conversion uses JavaScript's `Number` rules, so whitespace around a number is accepted, but `"12C"` is not.

## 2. Implement the report

Save `src/readings.tg`. The TypeScript tab is a complete alternative implementation, not generated output. Save it as `readings.ts` if you want to compare them.

```tangi title="readings.tg"
fn parseReading(raw: string): Result<number, string> {
    const value = match raw |> Number.parse {
        Ok(number) -> Ok(number),
        Err(_) -> Err(`invalid number: "${raw}"`),
    }?
    if value >= -50 && value <= 60 {
        Ok(value)
    } else {
        Err(`outside -50..60 C: "${raw}"`)
    }
}

fn parseBatch<T>(
    inputs: Array<string>,
    parse: (string) -> Result<T, string>,
): Result<Array<T>, string> {
    if inputs |> Array.isEmpty {
        Err("provide at least one reading")
    } else {
        inputs |> Array.mapResult(parse)
    }
}

fn summarize(inputs: Array<string>): Result<string, string> {
    const readings = parseBatch(inputs, parseReading)?
    const count = readings |> Array.length
    const total = readings |> Array.sum
    const average = (total / count) |> Number.toFixed(1)
    const warm = readings |> Array.count((value) => value >= 25)
    Ok(`Readings: ${count}; mean: ${average} C; at least 25 C: ${warm}`)
}

export fn report(inputs: Array<string>): string {
    match summarize(inputs) {
        Ok(summary) -> summary,
        Err(reason) -> `Error: ${reason}`,
    }
}
```

```ts title="readings.ts"
type Result<T> = { ok: true; value: T } | { ok: false; error: string };

function parseReading(raw: string): Result<number> {
  const value = Number(raw);
  if (raw.trim() === "" || Number.isNaN(value)) {
    return { ok: false, error: `invalid number: "${raw}"` };
  }
  if (value >= -50 && value <= 60) {
    return { ok: true, value };
  }
  return { ok: false, error: `outside -50..60 C: "${raw}"` };
}

function parseBatch<T>(inputs: string[], parse: (raw: string) => Result<T>): Result<T[]> {
  if (inputs.length === 0) {
    return { ok: false, error: "provide at least one reading" };
  }
  const values: T[] = [];
  for (const input of inputs) {
    const result = parse(input);
    if (!result.ok) return result;
    values.push(result.value);
  }
  return { ok: true, value: values };
}

function summarize(inputs: string[]): Result<string> {
  const parsed = parseBatch(inputs, parseReading);
  if (!parsed.ok) return parsed;
  const readings = parsed.value;
  const count = readings.length;
  const total = readings.reduce((sum, value) => sum + value, 0);
  const average = (total / count).toFixed(1);
  const warm = readings.filter((value) => value >= 25).length;
  return {
    ok: true,
    value: `Readings: ${count}; mean: ${average} C; at least 25 C: ${warm}`,
  };
}

export function report(inputs: string[]): string {
  const result = summarize(inputs);
  return result.ok ? result.value : `Error: ${result.error}`;
}
```

`Number.parse` returns a `Result`; the first match replaces its parsing error with a message containing the original argument. `?` returns an `Err` early or unwraps an `Ok`. `Array.mapResult` stops at the first bad reading, so aggregation runs only after every reading passes validation.

A pipe passes its left-hand value as the first argument of the next operation. `Array.count` counts readings of 25 or higher without storing a second array. `Number.toFixed(1)` gives a stable one-decimal display; it does not change the stored readings.

`parseBatch<T>` is generic over the validated value, not tied to temperature or even numbers. Pass another parser to reuse its nonempty-input rule and first-error behavior for humidity readings or structured station records. The callback owns domain validation; the generic traversal neither invents a default nor drops failures. Type inference supplies `T = number` at the temperature call, so the CLI needs no explicit type arguments or new syntax.

TypeScript can express the same guarantees with a discriminated union and narrowing. Tangi supplies the `Result` vocabulary, propagation operator and fallible array traversal; the TypeScript version spells out the early-return loop. Both expose just `report(string[]): string`, keeping their internal error representation out of the public API.

## 3. Add the CLI entry point

Create `main.ts` in the project root:

```ts title="main.ts"
import { report } from "#tangi/readings";

console.log(report(Bun.argv.slice(2)));
```

Bun's first two arguments are the runtime and script paths; the rest are the readings. This small CLI intentionally prints both reports and validation messages to stdout and exits normally. It does not claim that a failed batch succeeded: the printed result explicitly starts with `Error:`.

Build the Tangi module, then run the consumer:

```sh
bun run build
bun main.ts 18 22 26
bun main.ts 18 broken 26
bun main.ts 18 90
bun main.ts
```

The four Bun commands print exactly:

```text
Readings: 3; mean: 22.0 C; at least 25 C: 1
Error: invalid number: "broken"
Error: outside -50..60 C: "90"
Error: provide at least one reading
```

To run the handwritten TypeScript implementation instead, change only the import path in `main.ts` to `"./readings.ts"` and repeat the same Bun commands. No Tangi build is needed for that version; the API and output stay the same. Rebuild whenever you change `src/readings.tg` before running the generated version.

## What to try next

Run `bun main.ts -50 60` to exercise the inclusive boundaries, or `bun main.ts ""` to verify that blank input is not mistaken for zero. Try two invalid arguments: only the first error is reported, and no partial summary is printed.

Next, build a [checkout state machine](/tutorials/checkout/) with structured domain data and explicit business rules.
