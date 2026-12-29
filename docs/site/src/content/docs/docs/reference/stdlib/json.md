---
title: JSON
sidebar:
  order: 13
---

JSON serialization and parsing. `JSON.parse` returns `Result` instead of throwing. `JSON.stringify` preserves native JavaScript serialization, including exceptions.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `JSON.stringify` | `T -> Option<string>` | Serialize a value; `None` when JavaScript returns undefined |
| `JSON.parse` | `string -> Result<T, ParseError>` | Parse JSON syntax; the selected T is not runtime-validated |

## Examples

```tangi
const json = user |> JSON.stringify
// Some('{"name":"Alice","age":30}')

const parsed = json |> Option.map((text) => JSON.parse(text))
// Some(Ok({name: "Alice", age: 30}))

match JSON.parse(input) {
  Ok(data) -> process(data),
  Err(e) -> Console.error(e),
}
```

`None` and function values serialize to `None`; `Some(0)` serializes to `Some("0")`. Undefined-valued object fields are omitted, while undefined values and holes in arrays serialize as `null`. Null itself serializes to `Some("null")`. Cycles, BigInt values and throwing `toJSON` hooks retain native exceptions: this operation is not a validation or exception-catching API.

This corrects the former unconditional `string` signature. Callers must handle absence before passing serialized text to a string-only API. Use `Option.map`, a Some/None match, or an explicit application-specific fallback; do not silently substitute an empty string.

`JSON.parse<T>` preserves the caller-selected generic success type; it does not check fields or validate a schema. Valid but incomplete objects still return Ok. At an untrusted consumer boundary, explicitly choose `JSON.parse<unknown>(text)` (or annotate `Result<unknown, ParseError>`), then narrow the value or validate it with your existing schema library before reading fields. Choosing a domain type directly is a type assertion, not evidence that the payload satisfies it.
