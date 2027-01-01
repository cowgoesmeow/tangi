---
title: Number
sidebar:
  order: 6
---

Safe numeric operations. Parsing returns `Result` instead of `NaN`.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `Number.parse` | `string -> Result<number, ParseError>` | Strict parse (no partial, no NaN) |
| `Number.parseInteger` | `string -> Result<number, ParseError>` | Strict integer parse, not prefix truncation |
| `Number.clamp` | `number, number, number -> number` | Clamp between min and max |
| `Number.isFinite` | `number -> boolean` | Check if finite |
| `Number.isInteger` | `number -> boolean` | Check if integer |
| `Number.toFixed` | `number, number -> string` | Format with fixed decimals |
| `Number.toString` | `number -> string` | Convert to string |

## Examples

```tangi
// Safe parsing - no more NaN surprises
const result = "42" |> Number.parse
// Ok(42)

const bad = "not a number" |> Number.parse
// Err(ParseError)

// Must handle the Result
match Number.parse(input) {
  Ok(n)  -> processNumber(n),
  Err(_) -> showError("Invalid number"),
}

// Clamp to range
const score = rawScore |> Number.clamp(0, 100)
```

## Strict parsing, including bigint and boolean

```tangi
const decimal = Number.parse("12.5")
const integer = Number.parseInteger("12")
const large = BigInt.parse("9007199254740993")
const enabled = Boolean.parse("true")
const invalid = Number.parse("12oops") // Err, not Ok(12)
```

All four parsers return Results. `Number.parseInteger` rejects fractional input
instead of rounding or truncating it. `BigInt.parse` keeps integer precision
without converting through a JavaScript number. `Boolean.parse` is strict:
it is not JavaScript's truthiness conversion, where even `"false"` is true.
Handle Err explicitly, use a Result fallback, or propagate with `?` inside a
Result-returning function. A malformed input does not throw merely because
parsing failed. Avoid `parseInt` when accepting only a complete valid integer
is part of the input contract.
