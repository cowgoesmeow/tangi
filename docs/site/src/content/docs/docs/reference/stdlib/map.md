---
title: Map
sidebar:
  order: 7
---

Immutable key-value map operations. Operations that produce maps return new maps; inputs are never mutated. `Map<K, V>` can be used in annotations without a TypeScript import.
Omitting the parameters (`Map`) means `Map<unknown, unknown>`; write explicit key/value types when those types are known.

Data comes first: `Map.set(config, key, value)` is equivalent to `config |> Map.set(key, value)`.

## Functions

| Function | Signature | Description |
|----------|-----------|-------------|
| `Map.empty` | `() -> Map<K, V>` | Create an empty map |
| `Map.fromArray` | `(Array<(K, V)>) -> Map<K, V>` | Create a map from key-value pairs |
| `Map.get` | `(Map<K, V>, K) -> Option<V>` | Look up a value by key |
| `Map.set` | `(Map<K, V>, K, V) -> Map<K, V>` | Add or update a key-value pair |
| `Map.remove` | `(Map<K, V>, K) -> Map<K, V>` | Remove a key-value pair |
| `Map.has` | `(Map<K, V>, K) -> boolean` | Check if a key exists |
| `Map.keys` | `(Map<K, V>) -> Array<K>` | Get all keys |
| `Map.values` | `(Map<K, V>) -> Array<V>` | Get all values |
| `Map.entries` | `(Map<K, V>) -> Array<(K, V)>` | Get all key-value pairs |
| `Map.size` | `(Map<K, V>) -> number` | Number of entries |
| `Map.isEmpty` | `(Map<K, V>) -> boolean` | True if map has no entries |
| `Map.merge` | `(Map<K, V>, Map<K, V>) -> Map<K, V>` | Merge two maps (second wins on conflict) |
| `Map.mapValues` | `(Map<K, V>, (V, K) -> U) -> Map<K, U>` | Transform values, preserving keys and insertion order |
| `Map.filter` | `(Map<K, V>, (V, K) -> boolean) -> Map<K, V>` | Keep entries matching the value/key predicate |

## Examples

```floe
// Create a map from key-value pairs
const config = Map.fromArray([("host", "localhost"), ("port", "8080")])

// All operations are immutable
const updated = config
  |> Map.set("port", "3000")
  |> Map.set("debug", "true")

// Safe lookup returns Option
const port = Map.get(config, "port")   // Some("8080")
const missing = Map.get(config, "foo") // None

// Check membership
const hasHost = config |> Map.has("host")   // true

// Convert to arrays
const keys = config |> Map.keys      // ["host", "port"]
const values = config |> Map.values  // ["localhost", "8080"]

// Merge maps (second map's values win on key conflict)
const defaults = Map.fromArray([("port", "80"), ("host", "0.0.0.0")])
const merged = Map.merge(defaults, config)
// Map { "port" -> "8080", "host" -> "localhost" }
```

## Imported TypeScript maps

Exports backed by the standard TypeScript `Map<K, V>` retain their key and value types, whether inferred from `new Map(...)`, explicitly annotated, or named through a type alias.

```typescript
// states.ts
export const states: Map<string, string> = new Map([["ready", "yes"]]);
```

```floe
import { states } from "./states"

export fn lookup(key: string): Option<string> { Map.get(states, key) }
export fn present(key: string): boolean { Map.has(states, key) }
```

Wrong key or value types are rejected. Direct TypeScript methods such as `states.get(key)` and `states.has(key)` remain available; use the immutable `Map.*` operations when you want Floe's copy-on-update behavior. `ReadonlyMap` and objects or local interfaces that merely resemble a Map are not accepted as mutable `Map<K, V>` inputs.

Literal-union keys and values accept matching literal arguments in direct calls and pipes, but not wider `string` parameters. Local aliases (`const local = states`) keep typed native methods such as `local.get(key)`, `local.set(key, value)` and `local.size`; native `set`, `delete` and `clear` mutate their receiver.

Singleton literal types such as `Map<"ready", "yes">` follow the same rule. Mutable Map references are invariant in both key and value types: a `Map<string, "yes" | "no">` cannot be widened to `Map<string, string>`, because native `.set` could otherwise write an invalid value through that alias. Immutable `Map.*` operations still infer their types from the supplied map.

Native methods extracted as function values retain their Map receiver: `const get = states.get` can be called later as `get(key)`. Receiver expressions are evaluated once when the method is extracted. Partial immutable operations such as `Map.has(states, _)` retain singleton and union literal key types in their generated TypeScript callbacks.

Maps whose key or value types require lossy boundary wrapping, including nullable keys or values, remain on the structural TypeScript surface and cannot be passed to Floe `Map.*`. In particular, `null` and `undefined` are distinct JavaScript Map keys; Floe's `Option` must not silently conflate them.

## Audit and compatibility decisions

`size`, `has`, `set`, `remove` and `merge` keep their established names and argument order. `mapValues` names what changes; unlike mapping entry tuples, it cannot accidentally replace keys. Its callback and `filter` receive **value, then key**. Use `Map.entries` with array operations when transforming keys.

Callbacks may omit unused trailing parameters: `scores |> Map.filter((score) => score > 1)` ignores the key, and `Map.mapValues(scores, () => 0)` ignores both inputs. This works with inline callbacks and named functions, in direct calls and pipes.

`mapValues` and `filter` visit a snapshot of entries taken before the first callback. If a JavaScript callback mutates the source Map, newly inserted entries are not visited, and original entries retain their snapshotted values and order.

All key operations use JavaScript Map equality: object keys compare by identity, NaN equals NaN, and positive/negative zero are the same key. `remove` now uses that same rule, including removal of NaN keys, without changing the source map. Missing-key removal returns an unchanged-content copy.

```floe
const scores = Map.fromArray([("alice", 3), ("bob", 1)])
const labels = scores |> Map.mapValues((score, name) => `${name}: ${score}`)
const winners = scores |> Map.filter((score) => score > 1)
```
