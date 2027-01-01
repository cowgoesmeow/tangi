---
title: URLSearchParams
sidebar:
  order: 17
---

Read-only access to query-string parameters. Get one via `URL.searchParams` from a parsed URL, or build one directly with `URLSearchParams.parse` / `URLSearchParams.fromArray`.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `URLSearchParams.parse` | `(string) -> URLSearchParams` | Parse a query string. Malformed input becomes empty entries (never throws). |
| `URLSearchParams.fromArray` | `(Array<(string, string)>) -> URLSearchParams` | Build from a tuple list |
| `URLSearchParams.get` | `(URLSearchParams, string) -> Option<string>` | First value for a key, or `None` |
| `URLSearchParams.getAll` | `(URLSearchParams, string) -> Array<string>` | All values for a key |
| `URLSearchParams.has` | `(URLSearchParams, string) -> bool` | Whether a key is present |
| `URLSearchParams.keys` | `(URLSearchParams) -> Array<string>` | All keys (with duplicates) |
| `URLSearchParams.values` | `(URLSearchParams) -> Array<string>` | All values |
| `URLSearchParams.entries` | `(URLSearchParams) -> Array<(string, string)>` | All key/value pairs |
| `URLSearchParams.size` | `(URLSearchParams) -> number` | Total number of entries |
| `URLSearchParams.toString` | `(URLSearchParams) -> string` | Encoded query string, no leading `?` |

## Examples

```tangi
const p = URLSearchParams.parse("a=1&b=2&a=3")

const first = p |> URLSearchParams.get("a")        // Some("1")
const all = p |> URLSearchParams.getAll("a")       // ["1", "3"]
const n = p |> URLSearchParams.size                // 3
const s = p |> URLSearchParams.toString            // "a=1&b=2&a=3"
```

Build from a tuple list:

```tangi
const p = URLSearchParams.fromArray([("q", "tangi"), ("page", "2")])
p |> URLSearchParams.toString    // "q=tangi&page=2"
```

Native JavaScript methods follow their declared contracts; mutation methods modify the receiver. Use a readonly view when writes should be rejected, or construct a new URLSearchParams to retain the original value.
