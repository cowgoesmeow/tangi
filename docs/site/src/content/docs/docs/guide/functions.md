---
title: Functions & Bindings
---

## Immutable Bindings

Use `const` for immutable bindings at module scope or inside functions:

```tangi
const name = "Tangi"
const count = 42
const active = true
```

With type annotations:

```tangi
const name: string = "Tangi"
const count: number = 42
```

### Destructuring

```tangi
const (left, right) = getPair()      // `()` — tuple
const { name, age } = getUser()      // `{}` — record
```

Array destructuring (`const [a, b] = arr`) is a parse error in bindings — it would lie about runtime length. Use `Array.get(arr, i) ->
Option<T>` or a match pattern:

```tangi
match arr {
  [first, ..rest] -> todo,
  _ -> todo,
}
```

### Mutable Locals and Function Values

`let` declares a mutable local inside a function body. Reassign it with a standalone
`name = expression` statement; assignment is not an expression. Module bindings and
exports use `const` or `fn`. Parameters and `const` bindings cannot be reassigned;
record fields and array elements are mutable by default. `const` only prevents rebinding the name; readonly literals restrict writes.

Functions remain first-class values. This example stores a named function, then
replaces it with a closure of the same function type:

```tangi
type Transform = (number) -> number

fn increment(value: number): number { value + 1 }

export fn selectedResult(): number {
    const original: Transform = increment
    let transform: Transform = original
    transform = (value) => value * 2

    transform(21)
}
```

`selectedResult()` returns `42`. Use `const` instead of `let` when the selected
function will not change.

## Functions

```tangi
fn add(a: number, b: number): number {
  a + b
}
```

The last expression in a function body is the return value. The `return` keyword is not used in Tangi.

In multi-statement functions, `tangi fmt` adds a blank line before the final expression to visually separate the return value:

```tangi
fn loadProfile(id: string): Result<Profile, ApiError> {
    const user = fetchUser(id)?
    const posts = fetchPosts(user.id)?
    const stats = computeStats(posts)

    Profile(user, posts, stats)
}
```

Exported functions can infer their return type. Declare it explicitly to keep the public signature stable when the body changes:

```tangi
export fn greet(name: string): string {
  `Hello, ${name}!`
}

// The result annotation is optional, including on exports.
export fn double(value: number) { value * 2 }
```

### Generic Functions

Functions can declare type parameters using angle brackets after the function name:

```tangi
fn identity<T>(x: T): T { x }

fn pair<A, B>(a: A, b: B): (A, B) { (a, b) }

fn mapResult<T, U, E>(r: Result<T, E>, f: (T) -> U): Result<U, E> {
    match r {
        Ok(value) -> Ok(f(value)),
        Err(e) -> Err(e),
    }
}
```

When declared and inferred parameters are mixed, Tangi still infers the omitted
parameter types in explicit applications:

```tangi
fn pair<T>(left: T, right) { (left, right) }
const result: (string, number) = pair<string>("hello", 42)
```

In generated TypeScript, inferred trailing type parameters default to `unknown`.
TypeScript cannot partially infer type arguments: `pair<string>("hello", 42)`
therefore returns `readonly [string, unknown]` in a TypeScript caller. Omit type
arguments or supply both (`pair<string, number>(...)`) to retain both result types.


Generic functions compile directly to TypeScript generics:

```typescript
function identity<T>(x: T): T { return x; }
function pair<A, B>(a: A, b: B): readonly [A, B] { return [a, b] as const; }
```

Omitted parameter types can also infer generics. Their input/output relationship
is preserved in strict TypeScript and generated declarations:

```tangi
export fn identity(value) { value }

enum Reply<T> { Ready(T), Missing, }
export fn wrap(value) { Ready(value) }
```

Calling either function with a string preserves the string payload; a number
preserves the number payload. Add explicit parameter annotations when inference
cannot determine a supported signature, such as a receiver used only through
field or bracket access, or a destructuring pattern without an inferable default. Comparisons
need concrete operand evidence; annotate inputs when both are unconstrained.

### Default Parameters

```tangi
fn greet(name: string = "world"): string {
  `Hello, ${name}!`
}
```

### Anonymous Functions (Closures)

Use `(x) => expr` for inline anonymous functions:

```tangi
todos |> Array.map((t) => t.text)
items |> Array.reduce((acc, x) => acc + x.price, 0)
```

For simple field access, use dot shorthand:

```tangi
todos |> Array.filter(.done == false)
todos |> Array.map(.text)
users |> Array.sortBy(.name)
users |> Array.filter(.active && enabled)
items |> Array.map(.price * 2)
```

The shorthand reads one field. Here `enabled` comes from the surrounding scope; `&&` and `||` short-circuit as in an explicit callback. For two fields, write `(u) => u.active && u.verified`. If a value needs `?`, propagate it before the collection call so it exits the enclosing function, not the callback.

### Function Declarations and Function Values

Declare named functions with `fn`. Functions are also ordinary values: bind a closure or an existing function with `const`, pass it as an argument, or return it.

**Declaration** — parameters and an optional `: ReturnType` follow the name; the body is always braced:

```tangi
fn add(a: number, b: number): number { a + b }
```

**Value-binding form** — function expression on the right of `=`:

```tangi
// Plain value binding
const handleClick = () => setCount(count + 1)

// A named function type supplies the callback parameter and result types
type Handler = (Request) -> Promise<Response>
const placeOrder: Handler = (req) => req |> validate? |> price |> Ok
```

**When to pick which:**

- **Declaration** for named functions, including generic functions and methods.
- **Value binding** when storing or passing a function, especially one implementing a named function type.

In either form, the body must satisfy the declared type. See [inference and generic parameters](/docs/reference/semantics/#inference-and-generic-parameters).

### Function Types

Use `->` to describe function types:

```tangi
type Transform = (string) -> number
type Predicate = (Todo) -> boolean
type Callback = () -> ()
```

### Async Functions

A function is async when its body uses `|> await` (or `|> Promise.await`). The return type must be `Promise<T>` -- the compiler enforces this, just like `?` requires `Result<T, E>`:

```tangi
fn fetchUser(id: string): Promise<User> {
  const response = fetch(`/api/users/${id}`) |> await
  response.json() |> await
}
```

For functions without a return type annotation, the compiler infers `Promise<T>` automatically.

**`async fn` sugar.** When the return type is verbose (e.g. `Promise<Result<Option<T>, Error>>`), use `async fn f(): T { ... }` to write the inner type directly. The compiler wraps it in `Promise<>`:

```tangi
// Verbose
fn findUser(id: string): Promise<Result<Option<User>, Error>> {
  // ...
}

// Sugar — the Promise<> wrapper is implied
async fn findUser(id: string): Result<Option<User>, Error> {
  // ...
}
```

When the body supplies the awaited payload, both forms compile to an `async function` in TypeScript, even without an `await`. Async returns adopt returned promises recursively rather than nesting them. A non-`async` function that directly returns an existing `Promise<T>` instead forwards that promise unchanged. Callers still use `|> await` to unwrap. See the [Promise reference](/docs/reference/stdlib/promise/#async-fn-sugar) for details.

## Callback Flattening with `use`

The `use` keyword flattens nested callbacks. The rest of the block becomes the callback body:

```tangi
// Without use — deeply nested
File.open(path, (file) =>
    File.readAll(file, (contents) =>
        contents |> String.toUpper
    )
)

// With use — flat and readable
use file <- File.open(path)
use contents <- File.readAll(file)
contents |> String.toUpper
```

Zero-binding form for callbacks that don't pass a value:

```tangi
use <- Timer.delay(1000)
Console.log("step 1")
use <- Timer.delay(500)
Console.log("done")
```

`use` works with any function whose last parameter is a callback. It's complementary to `?` (which only works on Result/Option).

## What's Not Here

- **No `var`** — use `const`, or `let` for mutable locals inside function bodies
- **No `class`** - use functions and records
- **No `this`** - functions are pure by default
- **No `function*` generators** - use arrays and pipes
- **Distinct arrows** — `=>` for closures; `->` for match arms and function types; `:` for named-function return annotations
- **No `function` keyword** — use `fn` for named functions

These are removed intentionally. See the [introduction](/docs/guide/introduction) for the reasoning.
