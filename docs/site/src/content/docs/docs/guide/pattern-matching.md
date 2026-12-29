---
title: Pattern Matching
---

The `match` expression lets you branch on the shape of data. The compiler ensures every case is handled.

## Boolean Choices with `if`

Use `if` / `else` for boolean choices, and `match` for patterns and exhaustive multi-way choices:

```tangi
const label = if age < 13 {
  "child"
} else if age < 18 {
  "teen"
} else {
  "adult"
}
```

`if` is an expression: each branch returns its last expression. Every condition must be `boolean`, every branch must be braced, and a final `else` is required. Branch results must be compatible, using the same rules as `match`.

Conditions run once in source order, stopping at the first true condition. Only that branch runs; later conditions and unselected branches do not start async work either. Bindings inside a branch stay local to that branch, including a nested `if` inside an `else { ... }` block. Incompatible results are reported as `if branches` at the conflicting branch. You can nest `if` expressions, pass them as arguments, or use them in JSX.

Tangi does not treat nonempty strings or nonzero numbers as true. Write the comparison you mean, such as `if count > 0`. For an `Option` or `Result`, use `match` to handle both cases. If you accidentally quote a boolean condition, the editor and `tangi check --fix` can remove the quotes from `"true"` or `"false"`. Other strings require an explicit choice.

## Basic Match

```tangi
match status {
  "active" -> handleActive(),
  "inactive" -> handleInactive(),
  _ -> handleUnknown(),
}
```

## Matching on Result

```tangi
match fetchUser(id) {
  Ok(user) -> renderProfile(user),
  Err(error) -> renderError(error),
}
```

Both `Ok` and `Err` must be handled. Missing a case is a compile error.

## Matching on Option

```tangi
match findItem(id) {
  Some(item) -> renderItem(item),
  None -> renderNotFound(),
}
```

## Union Types

A variant's field shape — `(...)` for positional, `{ ... }` for named — is part of its contract. Pattern matching must use the same shape.

### Named-field variants

```tangi
enum Shape { Circle { radius: number }, Rectangle { width: number, height: number }, Triangle { base: number, height: number }, }

fn area(shape: Shape): number {
  match shape {
    Circle { radius } -> 3.14159 * radius * radius,
    Rectangle { width, height } -> width * height,
    Triangle { base, height: h } -> 0.5 * base * h,
  }
}
```

Inside a named pattern, `{ width }` is shorthand for `{ width: width }`. Use `{ width: w }` to rebind under a different name.

### Positional-field variants

```tangi
enum Shape { Circle(number), Rectangle(number, number), Triangle(number, number), }

fn area(shape: Shape): number {
  match shape {
    Circle(r) -> 3.14159 * r * r,
    Rectangle(w, h) -> w * h,
    Triangle(b, h) -> 0.5 * b * h,
  }
}
```

Pick the shape based on whether the fields carry meaningful names. Using the wrong pattern shape — `Circle { radius: r }` on a positional variant, or `Rectangle(w, h)` on a named variant — is a compile error.

Adding a new variant to `Shape` without updating the `match` is also a compile error.

## Range Patterns

```tangi
match score {
  0..59 -> "F",
  60..69 -> "D",
  70..79 -> "C",
  80..89 -> "B",
  90..100 -> "A",
  _ -> "Invalid",
}
```

## Record Destructuring

```tangi
match event {
  { kind: "click", x, y } -> handleClick(x, y),
  { kind: "keydown", key } -> handleKey(key),
  _ -> ignore(),
}
```

## Nested Patterns

```tangi
match result {
  Ok(Some(value)) -> process(value),
  Ok(None) -> useDefault(),
  Err(e) -> handleError(e),
}
```
Constructor payloads count toward exhaustiveness: `Some(true)` alone does not
cover `Some(false)`. Complementary boolean payloads and nested positional union
patterns can cover a constructor together. Guarded arms never supply coverage.
For unbounded payloads, use a binding, wildcard, or irrefutable tuple/record
destructuring, such as `Some(value)`, `Some(_)`, or `Some((a, b))`.
Tuple positions containing only such unrestricted patterns do not multiply the
cases to check. Restrictive named-field patterns and very large or deeply nested
combinations may require an unguarded fallback: coverage analysis uses a shared
work limit, including nested constructor expansion, and is conservative when
that limit is reached.


## String Patterns

Match strings with `{name}` captures to extract parts:

```tangi
fn route(url: string): Page {
  match url {
    "/users/{id}" -> fetchUser(id),
    "/users/{id}/posts/{postId}" -> fetchPost(id, postId),
    "/about" -> aboutPage(),
    _ -> notFound(),
  }
}
```

Captured variables (`id`, `postId`) are bound as `string` in the match arm body. The pattern compiles to regex matching with capture groups.

This is useful for URL routing, string parsing, and any case where you need to extract structured data from strings.

## Array Patterns

Match on array structure with head/tail destructuring:

```tangi
match items {
    [] -> "empty",
    [only] -> `just one: ${only}`,
    [first, second] -> "exactly two",
    [first, ..rest] -> `first is ${first}, rest has ${rest |> Array.length}`,
}
```

### Supported patterns

| Pattern | Matches | Binds |
|---|---|---|
| `[]` | Empty array | Nothing |
| `[a]` | Exactly 1 element | `a` |
| `[a, b]` | Exactly 2 elements | `a`, `b` |
| `[first, ..rest]` | 1 or more elements | `first` (head), `rest` (tail array) |
| `[first, second, ..rest]` | 2 or more elements | `first`, `second`, `rest` |
| `[_, ..rest]` | 1 or more, ignore head | `rest` |

### Exhaustiveness

`[]` combined with `[_, ..rest]` covers all cases (empty + non-empty):

```tangi
match items {
    [] -> "nothing here",
    [head, ..tail] -> `starts with ${head}`,
}
```

A pattern like `[a]` alone is NOT exhaustive - it only matches arrays of exactly one element.

## Wildcard

The `_` pattern matches anything. Place it last as a default:

```tangi
match value {
  1 -> "one",
  2 -> "two",
  _ -> "other",
}
```

## Guards

Use `when` to add a boolean condition to a match arm. Compare a count explicitly, for example `when count > 0`. Tangi rejects `when count` for a number. The guard runs only after the pattern matches.

```tangi
match user {
  User(age) when age >= 65 -> "senior",
  User(age) when age >= 18 -> "adult",
  User(age) -> "minor",
}
```

Bindings from the pattern are available in the guard expression.

Guards work with any pattern, including wildcards:

```tangi
match score {
  _ when score > 90 -> "excellent",
  _ when score > 70 -> "good",
  _ -> "needs improvement",
}
```

A guarded arm does not count as exhaustive coverage for its pattern. You still need an unguarded catch-all or complete coverage:

```tangi
match value {
  Ok(x) when x > 0 -> handle(x),
  // This alone is NOT exhaustive - the guard might fail.
  // Add unguarded arms:
  Ok(x) -> handleNegative(x),
  Err(e) -> handleError(e),
}
```

## Pipe into Match

You can pipe a value directly into `match` to combine pipelines with pattern matching:

```tangi
const label = price |> match {
    _ when _ < 10 -> "cheap",
    _ when _ < 100 -> "moderate",
    _ -> "expensive",
}
```

This works at the end of a pipeline chain:

```tangi
const label = product
    |> effectivePrice
    |> match {
        _ when _ < 10 -> "cheap",
        _ when _ < 100 -> "moderate",
        _ -> "expensive",
    }
```

`x |> match { ... }` is pure syntax sugar and compiles identically to `match x { ... }`. See [Pipes](/docs/guide/pipes/#pipe-into-match) for more details.

## Awaiting in match arms

Async functions can await inside `Some`/`None` arms, including multi-statement
blocks, using the usual `|> await` syntax:

```tangi
async fn loadLabel(id: Option<string>): string {
    match id {
        Some(value) -> fetchLabel(value) |> await,
        None -> "unknown",
    }
}
```

Only the selected arm runs. An arm without an await does not suspend merely
because another arm awaits. The subject is evaluated once, before the selected
arm; promise rejections propagate normally. Use `(operation() |> await)?` to
propagate an awaited `Result` error from the enclosing function.

This is language support, not a promise that the conservative TypeScript
migration tool can convert nullable async conditionals automatically.

## Exhaustiveness

The compiler checks that your match is exhaustive:

```tangi
// Compile error: non-exhaustive match on boolean
match enabled {
  true -> "on",
  // missing: false
}
```

This applies to:
- **Booleans** - must handle `true` and `false`
- **Result** - must handle `Ok` and `Err`
- **Option** - must handle `Some` and `None`
- **Unions** - must handle every variant (or use `_`)
- **Arrays** - `[]` + `[_, ..rest]` covers all cases (empty + non-empty)
