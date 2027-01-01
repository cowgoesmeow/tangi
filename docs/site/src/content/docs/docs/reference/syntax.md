---
title: Syntax Reference
---

## Comments

```tangi
// Line comment
/* Block comment */
/* Nested /* block */ comments */
```

## Declarations

Upgrading an existing project? Preview changes with `tangi check . --fix --dry-run`, then run `tangi check . --fix`. The compiler rewrites old function declarations and lambda arrows, and checks the updated modules together before writing. Review local `let` bindings: use `const` unless you reassign the name.

### Const

```tangi
const x = 42
const name: string = "hello"
export const PI = 3.14159

// Destructuring
const (a, b) = pair             // tuple
const { name, age } = user      // record
// (array destructuring not allowed in `const`; use `Array.get` or a match pattern)
```

### Mutable Locals

`let` is allowed only inside function bodies. Reassignment is a standalone statement,
not an expression; only a mutable local name may appear on its left side.

```tangi
fn nextCount(): number {
  let count = 0
  count = count + 1

  count
}
```

Function values follow the same rule; see [functions and bindings](/docs/guide/functions/#mutable-locals-and-function-values).

### Function

```tangi
fn name(param: Type): ReturnType {
  body
}

// Generic function — type parameters after the name
fn name<T>(param: T): T {
  body
}

fn name<A, B>(a: A, b: B): (A, B) {
  body
}

export fn name(param: Type): ReturnType {
  body
}

fn name(): Promise<T> {
  expr |> Promise.await
}

// async fn sugar — `async fn f(): T { ... }` means `fn f(): Promise<T> { ... }`
async fn name(): T {
  expr |> await
}
```

Generic calls infer callback parameter types from the other arguments, including
collection elements and named arguments supplied in a different order. Callback
results also inform later callbacks in source order:

```tangi
struct User { name: string }
fn apply<T, U>(value: T, callback: (T) -> U): U { callback(value) }
const users = [User { name: "Ada" }]
const names = apply(users, (items) => Array.map(items, (user) => user.name))
// names: Array<string>; neither callback needs a parameter annotation
```

Explicit callback annotations must still match the inferred input type, and
callback results must satisfy the function's declared return requirements.

### Type

```tangi
// Record
struct User {
  name: string,
  email: string,
}

// Union — positional ( ) or named { } fields
enum Shape { Circle(number), Rectangle(number, number), Named { width: number, height: number }, }

// Newtype (single-value wrapper)
enum OrderId { OrderId(number), }

// String literal union (for npm interop)
type HttpMethod = "GET" | "POST" | "PUT" | "DELETE"

// Structural alias
type Name = string

// Newtype (nominal)
enum UserId { UserId(string), }

// Opaque
#[opaque]
enum Email { Email(string), }

// Deriving traits
struct Point {
  x: number,
  y: number,
} deriving (Display)
```

### Use (Callback Flattening)

```tangi
// Single binding — rest of block becomes callback body
use x <- doSomething(arg)
doStuff(x)

// Zero binding
use <- delay(1000)
Console.log("done")

// Chaining
use a <- first()
use b <- second(a)
result(b)
```

### Impl Block

```tangi
impl Type {
  fn method(self): ReturnType {
    body
  }
}

impl Array<User> {
  fn adults(self): Array<User> {
    self |> Array.filter(.age >= 18)
  }
}
```

### Trait

```tangi
trait Display {
  fn display(self): string
}

// Trait with default implementation
trait Eq {
  fn eq(self, other: Self): boolean
  fn neq(self, other: Self): boolean {
    !(self |> eq(other))
  }
}

// Implement a trait
impl Display for User {
  fn display(self): string {
    `${self.name} (${self.age})`
  }
}
```

### Test Block

```tangi
test "addition works" {
  assert add(1, 2) == 3
  assert add(-1, 1) == 0
}
```

## Expressions

### Literals

```tangi
42              // number
3.14            // number
1_000_000       // number with separators (underscores for readability)
3.141_592       // float with separators
0xFF_FF         // hex with separators
"hello"         // string
const msg = `hello ${name}` // template literal
const tagged = tag`a ${x} b`   // tagged template literal — `tag` receives the strings and interpolated values
const ok = true            // boolean
const no = false           // boolean
const arr = [1, 2, 3]      // array
```

Underscores in number literals are purely visual — they are stripped during compilation. They can appear between any two digits but not at the start, end, or adjacent to a decimal point.

Each `${...}` must contain one complete Tangi expression. You can nest templates inside expressions. Write `\${name}` to display the literal text `${name}` instead of reading the variable.

Tagged template literals compile to byte-identical TypeScript, so they interoperate cleanly with npm libraries that expose a `` tag`...` `` API (Drizzle's `sql`, styled-components, emotion, graphql-tag). The tag must be a callable value; the runtime values at `${}` are passed as the variadic `...values` arguments.

### Operators

```tangi,ignore
a + b    a - b    a * b    a / b    a % b   // arithmetic
a == b   a != b   a < b    a > b             // comparison
a <= b   a >= b                               // comparison
a && b   a || b   !a                          // logical
a |> f                                        // pipe
expr?                                         // unwrap
```

### Pipe

```tangi,ignore
value |> transform
value |> f(other_arg, _)   // placeholder
value |> f(_.name, _.email) // explicit input projections; no implicit argument
value |> _.profile.name    // direct, nested field projection
a |> b |> c                // chaining
value |> match { ... }     // pipe into match
```

Projection fields are type-checked. The input is evaluated once before the
stage's left-to-right argument evaluation. `_.field` refers to the current
pipe input; `.field` is an accessor callback, not an input projection.

### Match

```tangi
match expr {
  pattern -> body,
  pattern when guard -> body,
  _ -> default,
}

// Pipe into match
expr |> match {
  pattern -> body,
  _ -> default,
}
```

Patterns: literals (`42`, `"hello"`, `true`), ranges (`1..10`), variants (`Ok(x)`), records (`{ x, y }`), string patterns (`"/users/{id}"`), bindings (`x`), wildcard (`_`), array patterns (`[first, ..rest]`).

### Record parameters

Named functions and anonymous functions can destructure a record parameter.
An alias after `:` renames a field locally; the type annotation follows the
closing brace:

```tangi
type User = { name: string, age: number }
fn greet({ name: display, age }: User): string {
  display
}
const greeting = greet({ name: "Ada", age: 37 })
```

Use an explicit named parameter type on named functions. Anonymous functions may
instead infer the record shape from the expected callback type. Missing fields
and incompatible field types are type errors, just as with ordinary parameters.

### Object literals

Object literal keys can be identifiers or quoted strings. Quote names containing
punctuation, spaces, or other characters that cannot occur in an identifier:

```tangi
const headers = { "Content-Type": "application/json", "X-Request-ID": "request-1" }
```

Quoted keys require an explicit value after `:`; identifier shorthand remains
available as `{ name }`. String escapes in keys have the same meaning as in
ordinary strings.

### Function Call

```tangi
f(a, b)
f(name: value)                 // named argument
f(a, b: 2, c: 3)               // positional first, then named
Constructor(a: 1)              // record constructor
Constructor(a: 2, ..existing)  // explicit fields first, spread last
```

Call rules:

- Positional arguments must precede named ones.
- Named arguments may appear in any order — the compiler reorders them to match the declaration.
- Every required parameter must be provided, either positionally or by name.
- A slot cannot be covered twice (positional + name for the same slot, or two named args with the same label).
- Defaulted parameters must be passed by name (not positionally) so a skipped default cannot silently shift a later value into the wrong slot.

### Explicit await and propagation

```tangi
export fn shipping(input: Result<number, string>, lookup: (number) -> Promise<Option<number>>) {
    const id = input?
    const price = lookup(id).await
    const cents = price |> Option.toResult("missing price")?
    Ok(cents + 300)
}
```

Use `task.await?` (or `task |> await?`) for a promised Result or Option. The await makes the function async. The `?` returns an Err or None from that function, without catching rejections. An unannotated function infers the union of propagated and returned errors. Return Ok or Some explicitly, and convert Option to Result yourself to give absence a domain error. A direct method call such as `object.await()` remains a call.

For a single chain use `order.map(load).map(price).map(save)`. Result supports map, mapErr, flatMap and orElse; Option supports map, flatMap and orElse. A promised receiver or callback result lifts the chain. Arrays still map to arrays, including arrays of promises.

Use local bindings when a later calculation needs both the original and the fetched value. In this example `quantity?` skips the price lookup on invalid input. A remote failure keeps its numeric status, so the inferred return is `Promise<Result<number, string | number>>`.

```tangi
export fn checkout(quantity: Result<number, string>, price: () -> Promise<Result<number, number>>) {
    const count = quantity?
    const cents = price().await?
    Ok(count * cents)
}
```

Use `Result.withError` for a constant replacement; it evaluates the replacement even on success. Use `mapErr` for an error-dependent or expensive conversion. In callbacks, `(_, item) => item` discards the first argument while preserving the second position. For keyed lookups, `Array.indexBy(rows, (row) => row.id)` retains rows; `Array.toMap(rows, (row) => (row.id, row.stock))` projects values. Both keep the last value for a duplicate key.

### Collect Block

```tangi
collect {
    const name = validateName(input.name)?
    const email = validateEmail(input.email)?
    ValidForm(name, email)
}
// Returns Result<T, Array<E>> — accumulates all errors from ?
```

### Constructors

```tangi
Ok(value)     // Result success
Err(error)    // Result failure
Some(value)   // Option present
None          // Option absent
```

### Builtins

```tangi
todo                              // placeholder, type never, emits warning
unreachable                       // assert unreachable, type never
parse<T>(value)                   // runtime type validation, returns Result<T, Error>
json |> parse<User>?              // pipe form (most common)
data |> parse<Array<Product>>?    // validates arrays
mock<T>                           // generate test data from type, returns T
mock<User>(name: "Alice")         // with field overrides
```

### Contextual keywords

**Every word may name a property.** JavaScript accepts any word as a property
name and so does Tangi, so a record field, a member, a named argument and a JSX
attribute take any word. The three roles differ in one thing only: whether the
word may also name a **value**.

| Role | Words | May name a value |
|---|---|---|
| Binding | `type`, `opaque`, `collect`, `parse`, `mock`, `todo`, `unreachable`, `clear`, `unchanged` | Yes |
| Property only | `for`, `enum`, `class`, `throw`, `null`, `undefined`, `any`, `as`, `void`, `function`, `return` | No binding; `null` is a literal and singleton type |
| Keyword | `const`, `let`, `fn`, `if`, `else`, `match`, `struct`, `impl`, `when`, `self`, `import`, `export`, `trait`, and the rest | No: Tangi reserves it |

`true` and `false` are the one exception. Tangi reads them as literals, not as
words, so `{ true: 1 }` is legal JavaScript and is not legal Tangi.

#### Binding words

Some keywords are only reserved in specific positions so they don't block
common names in user code (`type` as a JSON/DOM field, `todo` as a variable,
etc.). Outside those positions they parse as ordinary identifiers.

| Keyword | Acts as keyword when… |
|---|---|
| `type` | Starts an item (`type X = ...`) |
| `opaque` | Precedes `type` |
| `deriving` | Tails a record type (`... deriving (Display)`) |
| `mock`, `parse` | Followed by `<` (e.g. `parse<User>(value)`) |
| `collect` | Followed by `{` (`collect { ... }`) |
| `todo`, `unreachable`, `clear`, `unchanged` | No local binding with the same name is in scope |

```tangi
// `type` as a record field and a parameter name — both fine
struct Message {
    type: string,
    body: string,
}

fn make(type: string, body: string): Message {
    Message(type: type, body: body)
}

// JSX attribute
<input type="text" />

// `todo` is shadowed by the local binding
const todo = validateTodo(text)?
saveTodo(todo)   // reads the local — not the panic placeholder
```

#### Any word names a property

A record field, a member, a named argument, a dot shorthand and a JSX
attribute all take any word.

```tangi
struct Payload {
    for: string,
    class: string,
    function: string,
    if: string,
}

fn target(p: Payload): string { p.for }

fn view(p: Payload): JSX.Element { <label for="name" class="row" /> }

fn call(): string { render(for: "name", match: "exact") }

fn targets(rows: Array<Payload>): Array<string> { rows |> map(.for) }
```

#### Words that cannot name a value

A word JavaScript reserves cannot name a value, because the emitted
TypeScript would not compile: TypeScript reports `TS1389` for a variable named
`for` and `TS1390` for a parameter named `for`. A word Tangi reserves cannot
either, because Tangi needs it in its own position. Both report one error that
names the word:

```tangi,ignore
const for = 1                     // `for` is a reserved word in JavaScript
fn f(for: string): string { "x" }   // same, on the parameter
const match = 1                   // `match` is a keyword in Tangi
```

Rename the value instead.

A shorthand field is the one property position that also reads a value, so it
is narrower than the rest. `{ for }` and `Form { for }` both read back as
`for: for`, so Tangi reports the word and tells you to write the field out.
`{ self }` and `{ match ... }` stay blocks rather than object literals, for
the same reason.

`impl` starts inherent implementation blocks. `for` remains a keyword in these positions:
- `import { for Type } from "..."`
- `impl Trait for Type { ... }`

### Qualified Variants

```tangi
Filter.All              // zero-arg variant
Filter.Active           // zero-arg variant
Color.Blue(hex: "#00f") // variant with data

// Required when variant name is ambiguous (exists in multiple unions)
// Ok, Err, Some, None are always bare (built-in)
```

### Anonymous Functions (Closures)

```tangi
(a: number, b: number) => a + b
(x: number) => x * 2
() => doSomething()
```

Dot shorthand for field access:

```tangi
.name           // (x) => x.name
.id != id       // (x) => x.id != id
.done == false  // (x) => x.done == false
```

### Function Types

```tangi
type Callback = () -> ()
type Measure = (string) -> number
type Compare = (number, number) -> boolean
```

### JSX

```tangi
<Component prop={value}>children</Component>
<div className="box">text</div>
<Input />
<>fragment</>
```

## Imports

```tangi
import { name } from "module"
import { name as alias } from "module"
import { a, b, c } from "module"

// All imports use native JavaScript call behavior.
import { parseYaml } from "yaml-lib"
const result = Result.try(() => parseYaml(input), mapErr: Error.fromUnknown)
import { useState } from "react"
const (count, setCount) = useState(0)
import { type as arkType } from "arktype"
import { default as factory } from "some-lib"

// Import impl-block functions by type
import { for User } from "./helpers"
import { for Array, for Map } from "./collections"

// Mix regular and for-imports
import { Todo, Filter, for Array } from "./todo"
```

## Exports

```tangi
// Named exports — prefix any top-level declaration
export fn greet(name: string): string { "hi ${name}" }
export struct User { id: string, name: string }
export const PI = 3.14

// Default export — only the bare-identifier form is allowed. Required by
// Cloudflare Workers, Vite/Astro configs, Next.js pages, and anything else
// that loads `default` by shape.
const app = 42
export default app
// → compiles to: export { app as default };

// Anonymous default forms are parse errors — they are the TS foot-gun.
// export default 1                // ❌
// export default { k: v }         // ❌ bind the object first
// export default function() { }   // ❌ (`function` is also banned)

// Re-export from another module without importing into scope
export { Card, CardContent } from "@heroui/react"
export { Todo as TodoItem } from "./types"
```

At most one `export default` per module. The referenced name must be declared in the same module (`const`, `fn`, `type`, or `import`). A non-exported local is fine — the `export default` itself counts as the export.

## Patterns

Patterns appear inside `match` arms. The forms are:

```tangi,ignore
42                    // number literal
"hello"               // string literal
true                  // boolean literal
x                     // binding
_                     // wildcard
Ok(x)                 // variant
Some(inner)           // option
{ field, other }      // record destructure
1..10                 // range (inclusive)
[]                    // empty array
[only]                // single-element array
[first, ..rest]       // array with rest
"/users/{id}"         // string pattern with captures
_ when x > 10        // guard
```

## Mutation, readonly literals and exceptions

`const` fixes a binding, not the contents of its object. Records and arrays are
mutable by default. Write `readonly { ... }` or `readonly [ ... ]` to reject
writes through the resulting value; this is static checking, not `Object.freeze`.

```tangi
fn renamed() {
  const profile = { name: "Ada" }
  profile.name = "Grace"
  profile
}
const fixedProfile = readonly { name: "Ada" }
const fixedNumbers = readonly [1, 2]
// fixedProfile.name = "Grace" // rejected: readonly field
// fixedNumbers[0] = 3        // rejected: readonly element
```

Use ordinary unions, including `type Input = string | number`. `never` means
that an expression cannot complete normally; `throw` is such an expression.
`try`/`catch` is an expression; `finally` performs cleanup without replacing its
normal result. Catch bindings are unknown, not automatically Error.

```tangi
fn failureMessage(): string {
  try {
    throw "missing"
  } catch (cause) {
    Error.fromUnknown(cause).message
  } finally {
    Console.log("finished")
  }
}
```

All imported calls use native JavaScript exceptions, including npm calls.
`Result.try(() => operation(), mapErr: Error.fromUnknown)` explicitly catches
the chosen thunk; omit `mapErr` to retain unknown error values. A promise-returning
thunk produces `Promise<Result<...>>`: use `.await?` to await and propagate.
Neither `?` alone nor `parse<T>(operation())` catches the operation's exceptions.
