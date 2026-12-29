---
title: Array
sidebar:
  order: 1
---

Array operations never mutate the original; operations that produce arrays return new arrays.

Collection and value-transforming stdlib functions are **data-first**, so `Array.map(xs, f)` and `xs |> Array.map(f)` are equivalent. Zero-input constructors such as `Map.empty()` are ordinary calls.

```tangi
[3, 1, 2]
  |> Array.sort
  |> Array.map((n) => n * 10)
  |> Array.reverse
// [30, 20, 10]
```

Pass a stdlib operation directly as a callback when its data-first signature matches: `Array.map(xs, String.trim)` is equivalent to `Array.map(xs, (text) => String.trim(text))`, including in `xs |> Array.map(String.trim)` and `Array.map(_, String.trim)`. Tangi emits an adapter rather than accessing a nonexistent native `String.trim` method. Local functions and callback factories retain ordinary value semantics: the factory is evaluated once when the call or partial application is formed, not once per array element.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `Array.sort` | `(Array<number>) -> Array<number>` | Sort numerically (returns new array) |
| `Array.sortBy` | `(Array<T>, (T) -> number) -> Array<T>` | Sort by numeric key function |
| `Array.sortWith` | `(Array<T>, (T, T) -> number) -> Array<T>` | Sort with a comparator (negative, zero, positive) |
| `Array.map` | `(Array<T>, (T) -> U) -> Array<U>` | Transform each element |
| `Array.filter` | `(Array<T>, (T) -> boolean) -> Array<T>` | Keep elements matching predicate |
| `Array.find` | `(Array<T>, (T) -> boolean) -> Option<T>` | First element matching predicate |
| `Array.count` | `(Array<T>, (T) -> boolean) -> number` | Count matches in one pass, without allocating a filtered array |
| `Array.findMap` | `(Array<T>, (T) -> Option<U>) -> Option<U>` | First Some returned by the callback; stops immediately, or returns None |
| `Array.findIndex` | `(Array<T>, (T) -> boolean) -> Option<number>` | Index of first match |
| `Array.findLast` | `(Array<T>, (T) -> boolean) -> Option<T>` | Last element matching predicate |
| `Array.flatMap` | `(Array<T>, (T) -> Array<U>) -> Array<U>` | Map then flatten one level |
| `Array.filterMap` | `(Array<T>, (T) -> Option<U>) -> Array<U>` | Map + filter in one pass (keeps Some values) |
| `Array.at` | `(Array<T>, number) -> Option<T>` | Safe index access |
| `Array.contains` | `(Array<T>, T) -> boolean` | Check if element exists (structural equality) |
| `Array.head` | `(Array<T>) -> Option<T>` | First element |
| `Array.last` | `(Array<T>) -> Option<T>` | Last element |
| `Array.take` | `(Array<T>, number) -> Array<T>` | First n elements |
| `Array.takeWhile` | `(Array<T>, (T) -> boolean) -> Array<T>` | Take elements while predicate holds |
| `Array.drop` | `(Array<T>, number) -> Array<T>` | All except first n elements |
| `Array.dropWhile` | `(Array<T>, (T) -> boolean) -> Array<T>` | Drop elements while predicate holds |
| `Array.reverse` | `(Array<T>) -> Array<T>` | Reverse order (returns new array) |
| `Array.flatten` | `(Array<Array<T>>) -> Array<T>` | Flatten one level of nesting |
| `Array.reduce` | `(Array<T>, (U, T) -> U, U) -> U` | Fold with reducer and initial value |
| `Array.length` | `(Array<T>) -> number` | Number of elements |
| `Array.any` | `(Array<T>, (T) -> boolean) -> boolean` | True if any element matches predicate |
| `Array.all` | `(Array<T>, (T) -> boolean) -> boolean` | True if all elements match predicate |
| `Array.sum` | `(Array<number>) -> number` | Sum all elements |
| `Array.join` | `(Array<string>, string) -> string` | Join elements with separator |
| `Array.isEmpty` | `(Array<T>) -> boolean` | True if array has no elements |
| `Array.chunk` | `(Array<T>, number) -> Array<Array<T>>` | Split into positive-integer-sized chunks; invalid sizes return `[]` |
| `Array.unique` | `(Array<T>) -> Array<T>` | Remove duplicate elements |
| `Array.uniqueBy` | `(Array<T>, (T) -> U) -> Array<T>` | Deduplicate by key function (keeps first) |
| `Array.indexOf` | `(Array<T>, T) -> Option<number>` | First structurally equal index; None if not found |
| `Array.groupBy` | `(Array<T>, (T) -> string) -> Record<string, Array<T>>` | Group elements by key function |
| `Array.zip` | `(Array<T>, Array<U>) -> Array<(T, U)>` | Pair elements by index, stopping at the shorter array |
| `Array.concat` | `(Array<T>, Array<T>) -> Array<T>` | Concatenate two arrays |
| `Array.append` | `(Array<T>, T) -> Array<T>` | Append an element to the end |
| `Array.prepend` | `(Array<T>, T) -> Array<T>` | Prepend an element to the start |
| `Array.from` | `(Array<T>, (T, number) -> U) -> Array<U>` | Map array elements with their zero-based index |
| `Array.partition` | `(Array<T>, (T) -> boolean) -> (Array<T>, Array<T>)` | Split into (matching, non-matching) |
| `Array.partitionMap` | `(Array<T>, (T) -> Result<U, E>) -> (Array<U>, Array<E>)` | Map once per item, keeping successes and errors separately |
| `Array.toMap` | `(Array<T>, (T) -> (K, V)) -> Map<K, V>` | Visit present elements once, last value wins; keys retain first insertion order |
| `Array.indexBy` | `(Array<T>, (T) -> K) -> Map<K, T>` | Keep the last item for each key. Use `groupBy` to keep every item per string key. |
| `Array.intersperse` | `(Array<T>, T) -> Array<T>` | Insert element between every pair |
| `Array.mapResult` | `(Array<T>, (T) -> Result<U, E>) -> Result<Array<U>, E>` | Map fallible function, short-circuit on first Err |

## Examples

```tangi
// Sort returns a new array, original unchanged
const nums = [3, 1, 2]
const sorted = Array.sort(nums)     // [1, 2, 3]
// nums is still [3, 1, 2]

// Array.sort takes an Array<number> and nothing else. Sort any other
// element type by a numeric key with sortBy, or by a comparator with
// sortWith.
const byPrice = products |> Array.sortBy(.price)
const byTitle = products |> Array.sortWith((a, b) => a.title |> String.localeCompare(b.title))

// Safe access returns Option
const first = Array.head([1, 2, 3])  // Some(1)
const empty = Array.head([])         // None

// Structural equality for contains
const user1 = User { name: "Ryan" }
const found = Array.contains(users, user1)  // true if any user matches by value

// Pipe chains with dot shorthand
const result = users
  |> Array.filter(.active)
  |> Array.sortWith((a, b) => a.name |> String.localeCompare(b.name))
  |> Array.take(10)
  |> Array.map(.email)

// Check predicates
const hasAdmin = users |> Array.any(.role == "admin")   // true/false
const allActive = users |> Array.all(.active)           // true/false

// Aggregate
const total = [1, 2, 3] |> Array.sum             // 6
const csv = ["a", "b", "c"] |> Array.join(", ")  // "a, b, c"

// filterMap — map + filter in one pass
const ages = inputs |> Array.filterMap((s) => Number.parse(s) |> Result.toOption)

// Count matching items without building a temporary array.
const positives = [-1, 0, 3] |> Array.count((x) => x > 0)

// With the array missing, name the element type on the predicate.
const countPositive = Array.count(_, (x: number) => x > 0)
const matches = countPositive([-1, 0, 3])  // 1

// findMap — stop at the first successful conversion (including 0, false or "")
const firstAge = inputs |> Array.findMap((s) => Number.parse(s) |> Result.toOption)
const directAge = Array.findMap(inputs, (s) => Number.parse(s) |> Result.toOption)
// Visits left to right; empty arrays and all-None callbacks return None.

// partition — split into two groups
const (adults, minors) = users |> Array.partition(.age >= 18)

// partitionMap — retain both parsed values and parse errors
const (numbers, errors) = ["0", "bad", "2"] |> Array.partitionMap((s) => Number.parse(s))
// Calls Number.parse once per item, left to right; preserves order within each array.
// Empty input returns ([], []). Ok(0), Ok(false), Ok("") and falsey errors are retained.
// Unlike mapResult, it does not stop at an error. Callback exceptions still propagate.
// Like Array.map, partitionMap skips sparse holes and ignores elements appended during traversal.

// intersperse — great for React
const items = ["Home", "About", "Contact"]
  |> Array.intersperse(" | ")
// ["Home", " | ", "About", " | ", "Contact"]

// Utilities
const empty = Array.isEmpty([])          // true
const chunks = [1, 2, 3, 4, 5] |> Array.chunk(2)   // [[1, 2], [3, 4], [5]]
const deduped = [1, 2, 2, 3] |> Array.unique        // [1, 2, 3]
const dedupedBy = users |> Array.uniqueBy(.email)   // keeps first per unique email
const idx = ["a", "b", "c"] |> Array.indexOf("b")  // Some(1)
const grouped = users |> Array.groupBy(.role)        // { admin: [...], user: [...] }
```

## Array and tuple indexing

`xs[i]` and `Array.at(xs, i)` both return `Option<T>` for `Array<T>`. Match `Some(value)` or `None` even for a literal index: the array may be empty. For a fixed tuple such as `("Bay", 0)`, `pair[1]` returns a `number` directly. A dynamic or out-of-range tuple index is a compile error.

An array of optional values needs an extra distinction when indexing: a missing element and a present `None` would both become `undefined`. Store a record such as `{ reading: Option<number> }` per element instead. `Some(row)` then means the row exists, even if `row.reading` is `None`.

## Naming, argument order and compatibility

The 0.12 audit keeps established names and argument order rather than adding aliases:

- Arrays and strings use `length`; maps and sets use `size`. Membership is `Array.contains` / `String.contains`, but `Map.has` / `Set.has`, matching their existing APIs.
- `Array.reduce(xs, reducer, initial)` keeps the reducer before the initial value; the reducer receives `(accumulator, element)`. Use `xs |> Array.reduce(reducer, initial)`.
  Tangi infers the accumulator from the initial value, including tuples. For example, `xs |> Array.reduce((acc, x) => (acc[0] + x, acc[1] + 1), (0, 0))` computes the sum and count of an `Array<number>` without callback annotations. The reducer must return the same accumulator type.
- Value callbacks follow the data argument. Indexed mapping is `xs |> Array.from((element, index) => ...)`. Map callbacks receive `(value, key)`; set callbacks receive the element.
- `Array.contains` and `Array.indexOf` both compare values structurally and skip holes in sparse arrays. `unique` and `uniqueBy` retain JavaScript Set equality (objects/keys by identity; NaN deduplicates). Use a primitive key with `uniqueBy` when deduplicating records by a field.
- `Array.at` retains zero-based bracket indexing: negative and fractional indices return None, not end-relative access. `take` and `drop` retain JavaScript slice count conversion, including negative counts relative to the end.

Safety corrections in 0.12:

- `zip` truncates to the shorter input instead of producing an undefined second element under a non-optional tuple type. Code relying on left-array-length padding must handle that explicitly.
- `chunk` accepts only positive finite integers. Zero, negative, fractional, NaN and infinite sizes return `[]`, rather than hanging or producing overlapping/empty chunks.
- `from` now checks an `Array<T>` input and an element-typed callback. Its former unconstrained input signature accepted non-iterables and gave array callbacks the wrong type. Migrate string input with `text |> String.toArray |> Array.from(mapper)`; this preserves Unicode code points and their indices. For other iterables, provide a typed TypeScript adapter such as `export const iterableToArray = <T>(xs: Iterable<T>): T[] => Array.from(xs)` and pipe its array result into `Array.from(mapper)`. This makes iterable conversion explicit without admitting non-iterable values.

```tangi
const pairs = [1, 2, 3] |> Array.zip(["a"]) // [(1, "a")]
const indexed = [10, 10] |> Array.from((n, i) => n + i) // [10, 11]
const invalidChunks = [1, 2] |> Array.chunk(0) // []
```
