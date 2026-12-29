---
title: Set
sidebar:
  order: 8
---

Immutable unique collection operations. Operations that produce sets return new sets; inputs are never mutated. `Set<T>` can be used in annotations without a TypeScript import.
Omitting the parameter (`Set`) means `Set<unknown>`; write an explicit element type when it is known.

Data comes first: `Set.diff(a, b)` is equivalent to `a |> Set.diff(b)`.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `Set.empty` | `() -> Set<T>` | Create an empty set |
| `Set.fromArray` | `(Array<T>) -> Set<T>` | Create a set from an array |
| `Set.toArray` | `(Set<T>) -> Array<T>` | Convert a set to an array |
| `Set.add` | `(Set<T>, T) -> Set<T>` | Add an element |
| `Set.remove` | `(Set<T>, T) -> Set<T>` | Remove an element |
| `Set.has` | `(Set<T>, T) -> boolean` | Check if an element exists |
| `Set.size` | `(Set<T>) -> number` | Number of elements |
| `Set.isEmpty` | `(Set<T>) -> boolean` | True if set has no elements |
| `Set.union` | `(Set<T>, Set<T>) -> Set<T>` | Union of two sets |
| `Set.intersect` | `(Set<T>, Set<T>) -> Set<T>` | Intersection of two sets |
| `Set.diff` | `(Set<T>, Set<T>) -> Set<T>` | Difference (elements in first but not second) |
| `Set.map` | `(Set<T>, (T) -> U) -> Set<U>` | Transform elements, deduplicating results in first-occurrence order |
| `Set.filter` | `(Set<T>, (T) -> boolean) -> Set<T>` | Keep elements matching the predicate |

## Examples

```tangi
// Create a set from an array
const tags = Set.fromArray(["urgent", "bug", "frontend"])

// All operations are immutable
const updated = tags
  |> Set.add("backend")
  |> Set.remove("frontend")

// Check membership
const isUrgent = tags |> Set.has("urgent")   // true

// Set operations
const teamA = Set.fromArray(["alice", "bob", "carol"])
const teamB = Set.fromArray(["bob", "carol", "dave"])

const everyone = Set.union(teamA, teamB)       // {"alice", "bob", "carol", "dave"}
const overlap = Set.intersect(teamA, teamB)    // {"bob", "carol"}
const onlyA = Set.diff(teamA, teamB)           // {"alice"}

// Convert back to array
const tagList = tags |> Set.toArray
```

## Audit and compatibility decisions

The audit retains `size`, `has`, `intersect` and `diff`; no `length`, `contains`, `intersection` or `difference` aliases are added. `diff` is directional: elements of the first set absent from the second. Mapping may reduce the size when several inputs produce the same result.

Membership, removal, deduplication and set algebra use JavaScript Set equality: objects compare by identity, NaN equals NaN, and positive/negative zero are the same element. `remove` now also removes NaN correctly. New sets preserve iteration order; map results keep the first occurrence of each output.

```tangi
const categories = Set.fromArray([1, 2, 3])
  |> Set.map((n) => if n > 1 { "many" } else { "one" })
  |> Set.toArray // ["one", "many"]
const high = Set.fromArray([1, 2, 3]) |> Set.filter((n) => n > 1)
```
