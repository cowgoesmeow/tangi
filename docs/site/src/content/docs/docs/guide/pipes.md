---
title: Pipes
---

The pipe operator `|>` chains transformations left-to-right, making data flow readable.

## Basic Pipes

```tangi
// Pipe the left side as the first argument to the right side
const result = "hello" |> toUpperCase
// Compiles to: toUpperCase("hello")
```

## Chaining

```tangi
const result = users
  |> filter(.active)
  |> map(.name)
  |> sortWith(compareName)
  |> join(", ")
```

Compiles to:

```typescript
let result = join(sortWith(map(filter(users, (u) => u.active), (u) => u.name), compareName), ", ");
```

The piped version reads like a recipe: take users, filter, map, sort, join.

## Placeholder `_`

When the piped value isn't the first argument, use `_`:

```tangi
fn add(a: number, b: number): number { a + b }
const result = 5 |> add(3, _)
// Compiles to: add(3, 5)
```

```tangi
const result = value
  |> multiply(2)
  |> add(10, _)
  |> toString
```

## Projecting the Pipe Input

Use `_.field` to read a field of the current pipe input, or chain fields:

```tangi
user |> greet(_.name)
user |> greet(_.profile.name)
user |> sendEmail(_.email, "Welcome")
user |> sendEmail(_.email, _.name)
user |> _.profile.name
```

These mean `greet(user.name)`, `greet(user.profile.name)`,
`sendEmail(user.email, "Welcome")`, `sendEmail(user.email, user.name)` and
`user.profile.name`. An explicit projection suppresses implicit first-argument
insertion. A bare `_` in the same call still refers to the whole input.

The input is evaluated exactly once, before any stage arguments. Arguments are
evaluated left-to-right as written, even when named arguments change their final
parameter order. Each field is checked against its receiver's type; editors offer
field completions, hover types and jumps to field declarations.

`_.name` reads the **piped value**. In contrast, `.name` in `users |> map(.name)`
is a callback that reads each **item**. Nested pipes and closures have their own
placeholder scope; an outer pipe does not capture their placeholders. Bare `_`
outside a pipe continues to create partial applications.

A callback captured by a partial application gets its parameter type from the
function signature, even with named arguments. Only the holes become parameters:

```tangi
fn adjust(value: number, transform: (number) -> number): number { transform(value) }
const next = adjust(_, (n) => n + 1)
const values = [1, 2] |> Array.map(next)
```

## Dot Shorthand

For simple field access or comparisons, use `.field`:

```tangi
todos |> Array.filter(.done == false)
todos |> Array.map(.text)
users |> Array.sortBy(.name)
```

`.field` creates an implicit closure. `.done == false` is shorthand for `(t) => t.done == false`.

For anything more complex, use an arrow closure:

```tangi
todos |> Array.map((t) => Todo(done: !t.done, ..t))
```

## Method-Style Pipes

Pipes work with any function, including methods accessed via imports:

```tangi
import { map, filter, reduce } from "ramda"

const total = orders
  |> filter(.status == "complete")
  |> map(.amount)
  |> reduce((sum, n) => sum + n, 0, _)
```

## Debugging with `tap`

`tap` runs a side-effect function (like logging) without breaking the pipeline:

```tangi
const result = users
  |> Array.filter(.active)
  |> tap(Console.log)          // logs filtered users, passes them through
  |> Array.map(.name)
  |> Array.sortWith((a, b) => a |> String.localeCompare(b))
```

`Array.sort` takes an `Array<number>`, so a list of names sorts with
`Array.sortWith` and a comparator.

`tap` calls the function you give it (for side effects like logging), then returns the original value unchanged. It compiles to an IIFE that calls the function and returns the value.

## Pipe into Match

You can pipe a value directly into `match` to combine pipelines with pattern matching:

```tangi
const label = price |> match {
    _ when _ < 10 -> "cheap",
    _ when _ < 100 -> "moderate",
    _ -> "expensive",
}
```

This is equivalent to `match price { ... }` but lets you keep the pipeline flowing:

```tangi
const message = response.status
    |> match {
        200..299 -> "success",
        404 -> "not found",
        500..599 -> "server error",
        s -> `unexpected: ${s}`,
    }
```

It works at the end of a chain too:

```tangi
const label = product
    |> effectivePrice
    |> match {
        _ when _ < 10 -> "cheap",
        _ when _ < 100 -> "moderate",
        _ -> "expensive",
    }
```

`x |> match { ... }` compiles identically to `match x { ... }`. It is pure syntax sugar for pipeline ergonomics.

## When to Use Pipes

Pipes replace nested function calls with a flat, left-to-right sequence:

| Instead of | Use |
|---|---|
| `c(b(a(x)))` | `x \|> a \|> b \|> c` |
| `x.map(...).filter(...).reduce(...)` | `x \|> map(...) \|> filter(...) \|> reduce(...)` |
| Temporary variables | Direct piping |

## Operators

Tangi separates closures, matching and piping:

```
=>    anonymous functions
      (x) => x + 1
->    match arms and function types
      Ok(x) -> x, (string) -> number
:     named-function return annotation
      fn add(a: number, b: number): number { a + b }
|>    pipe data
      data |> transform
```

Each has a distinct purpose. No ambiguity.
