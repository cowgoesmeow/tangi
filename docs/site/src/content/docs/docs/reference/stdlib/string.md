---
title: String
sidebar:
  order: 5
---

Pipe-friendly, data-first string operations: `String.replace(text, search, replacement)` is equivalent to `text |> String.replace(search, replacement)`.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `String.trim` | `string -> string` | Remove whitespace from both ends |
| `String.trimStart` | `string -> string` | Remove leading whitespace |
| `String.trimEnd` | `string -> string` | Remove trailing whitespace |
| `String.split` | `string, string -> Array<string>` | Split by separator |
| `String.toArray` | `string -> Array<string>` | Split into Unicode code points (not grapheme clusters) |
| `String.replace` | `string, string, string -> string` | Replace first occurrence |
| `String.replaceAll` | `string, string, string -> string` | Replace all non-overlapping occurrences |
| `String.startsWith` | `string, string -> boolean` | Check prefix |
| `String.endsWith` | `string, string -> boolean` | Check suffix |
| `String.contains` | `string, string -> boolean` | Check if substring exists |
| `String.toUpperCase` | `string -> string` | Convert to uppercase |
| `String.toLowerCase` | `string -> string` | Convert to lowercase |
| `String.length` | `string -> number` | UTF-16 code unit count |
| `String.isEmpty` | `string -> boolean` | True only for the empty string |
| `String.slice` | `string, number, number -> string` | Extract substring |
| `String.padStart` | `string, number, string -> string` | Pad from the start |
| `String.padEnd` | `string, number, string -> string` | Pad from the end |
| `String.repeat` | `string, number -> string` | Repeat n times |
| `String.localeCompare` | `string, string -> number` | Locale-aware string comparison |

## Examples

```tangi
// Pipe-friendly
const cleaned = "  Hello, World!  "
  |> String.trim
  |> String.toLowerCase
  |> String.replace("world", "tangi")
// "hello, tangi!"

// Split and process
const words = "one,two,three"
  |> String.split(",")
  |> Array.map((w) => String.toUpperCase(w))
// ["ONE", "TWO", "THREE"]
```

## Audit and compatibility decisions

The audit keeps existing names and argument order. `replace` still replaces only the first occurrence; use `replaceAll` for all occurrences instead of changing existing behavior. Both accept a literal search string, not a regular expression, and retain JavaScript replacement substitutions such as `$&` (matched text) and `$$` (a dollar sign). An empty search in `replaceAll` inserts the replacement before, between and after UTF-16 code units.

`length`, `slice` and `split("")` use JavaScript UTF-16 semantics, not grapheme counts. For example, `"😀" |> String.length` is `2`. `isEmpty` does not trim whitespace. Locale-sensitive behavior remains explicit in `localeCompare`.

`toArray` is the explicit code-point conversion: `"a😀" |> String.toArray` is `["a", "😀"]`, while `split("")` separates the surrogate pair. Combining marks are still separate code points.

To migrate string input previously passed to `Array.from(text, mapper)`, use `text |> String.toArray |> Array.from(mapper)`. The mapper still receives a full code point and its zero-based code-point index:

```tangi
const indexed = "a😀" |> String.toArray |> Array.from((ch, i) => `${i}:${ch}`)
// ["0:a", "1:😀"]
```

```tangi
const first = "a-b-a" |> String.replace("a", "x") // "x-b-a"
const every = "a-b-a" |> String.replaceAll("a", "x") // "x-b-x"
const blank = "" |> String.isEmpty // true
```
