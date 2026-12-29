---
title: RegExp
sidebar:
  order: 18
---

Regular expression compilation and matching. The Tangi `RegExp` type is the runtime `RegExp` — passing it to TS APIs that take `RegExp` is zero-cost.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `RegExp.compile` | `(string, string) -> Result<RegExp, ParseError>` | Compile pattern + flags. Returns `Err` on invalid syntax. |
| `RegExp.test` | `(RegExp, string) -> bool` | Whether the pattern matches the string |
| `RegExp.exec` | `(RegExp, string) -> Option<Array<Option<string>>>` | First match's full text + capture slots, or `None` |
| `RegExp.source` | `(RegExp) -> string` | The original pattern string |
| `RegExp.flags` | `(RegExp) -> string` | The flags string (e.g. `"i"`, `"gm"`) |

## Examples

```tangi
match RegExp.compile("^[a-z]+", "i") {
    Ok(r) -> {
        const isWord = r |> RegExp.test("Hello")        // true
        const captures = r |> RegExp.exec("Hello world")
        // captures: Some([Some("Hello")])
    },
    Err(e) -> Console.error(e.message),
}
```

The `flags` argument is required — pass `""` when you don't need any. Common flags:

| Flag | Meaning |
|------|---------|
| `"i"` | Case-insensitive |
| `"g"` | Global (find all matches) |
| `"m"` | Multiline (`^` / `$` match line boundaries) |
| `"s"` | Dot matches newline |
| `"u"` | Unicode |

`RegExp.exec` preserves every native capture slot: an unmatched optional group is `None`, an empty matched group is `Some("")`, and no match is outer `None`. For example, `(a)?b` on `"b"` returns `Some([Some("b"), None])`. The full-match slot is always present. This is a signature correction: callers must handle an absent capture rather than treating every slot as a string.

The name mirrors `RegExp.prototype.exec`. With `"g"` or `"y"`, the original regex's `lastIndex` advances between calls; a failed match resets it to zero. No cloning or resetting is added by Tangi. Direct and piped calls have identical state behavior.
