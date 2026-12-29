---
title: Operators Reference
---

## Arithmetic

| Operator | Description | Example |
|----------|-------------|---------|
| `+` | Addition | `a + b` |
| `-` | Subtraction / negation | `a - b`, `-x` |
| `*` | Multiplication | `a * b` |
| `/` | Division | `a / b` |
| `%` | Modulo | `a % b` |

## Comparison

Compare values of compatible types. Equality checks array elements in order and record fields by name. Null is present and differs from `None` (undefined). Clearing a `Settable` field also differs from leaving it unchanged.

| Operator | Description | Compiles to |
|----------|-------------|-------------|
| `==` | Equal | Structural equality |
| `!=` | Not equal | Negated structural equality |
| `<` | Less than | `<` |
| `>` | Greater than | `>` |
| `<=` | Less or equal | `<=` |
| `>=` | Greater or equal | `>=` |

Arrays compare by length and entries. Maps compare native keys and structural values; sets compare native membership. Insertion order does not matter. Object keys and set members keep their JavaScript identity.

## Logical

| Operator | Description | Example |
|----------|-------------|---------|
| `&&` | Logical AND | `a && b` |
| `\|\|` | Logical OR | `a \|\| b` |
| `!` | Logical NOT | `!a` |

## Pipe

| Operator | Description | Example |
|----------|-------------|---------|
| `\|>` | Pipe | `x \|> f` |
| `\|>?` | Pipe-unwrap | `x \|>? f` |

The pipe operator passes the left side as the first argument to the right side. Use `_` as a placeholder for non-first-argument positions.
Use `_.field` (including nested chains) to project the current input. Explicit
projections suppress first-argument insertion: `user |> greet(_.name)` means
`greet(user.name)`, while `user |> _.profile.name` directly reads the nested
field. The input is evaluated once before the stage arguments, which run
left-to-right. `.field` remains a callback accessor.

```tangi
const a = x |> f          // f(x)
const b = x |> f(a, _)    // f(a, x)
const c = x |> f |> g     // g(f(x))
const d = x |> match {
    Ok(v) -> v,
    Err(_) -> 0,
}
```

The pipe-unwrap operator `|>?` pipes the value and then unwraps the result — equivalent to `(x |> f)?`.

```tangi
x |>? f         // (x |> f)? — unwraps Result/Option, returns early on Err/None
```

## Unwrap

| Operator | Description | Example |
|----------|-------------|---------|
| `?` | Unwrap Result/Option | `expr?` |

The `?` operator unwraps `Ok(value)` or `Some(value)`, and returns early with `Err(e)` or `None` on failure. Only valid inside functions that return `Result` or `Option`.

## Spread and Range

| Operator | Context | Example |
|----------|---------|---------|
| `..` | Record spread in brace construction (must be last) | `User { name: "New", ..existing }` |
| `..` | Array rest in match patterns | `[first, ..rest]` |
| `...` | Type spread in record definitions | `struct B { ...A, extra: string }` |
| `1..10` | Range pattern in match | `match n { 1..10 -> "small" }` |

## Arrow and Closure Operators

| Operator | Context | Meaning |
|----------|---------|---------|
| `=>` | Anonymous functions | `(x) => x + 1` |
| `->` | Match arms and function types | `Ok(x) -> x`, `(string) -> number` |
| `=` | Mutable-local reassignment statement | `count = count + 1` (inside a function with `let count`) |
| `.field` | Dot shorthand | `.name` (implicit field-access closure) |
| `\|>` | Pipes | `data \|> transform` |

## Precedence (high to low)

1. Unary: `!`, `-`
2. Multiplicative: `*`, `/`, `%`
3. Additive: `+`, `-`
4. Comparison: `<`, `>`, `<=`, `>=`
5. Equality: `==`, `!=`
6. Logical AND: `&&`
7. Logical OR: `||`
8. Pipe: `|>`
9. Unwrap: `?`
