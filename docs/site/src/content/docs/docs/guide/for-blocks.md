---
title: Impl Blocks
---

`impl` blocks let you group functions under a type. Think of them as methods without classes. `self` is an explicit parameter, not magic.

## Basic Usage

```floe
struct User { name: string, age: number }

impl User {
  fn display(self): string {
    `${self.name} (${self.age})`
  }

  fn isAdult(self): boolean {
    self.age >= 18
  }

  fn greet(self, greeting: string): string {
    `${greeting}, ${self.name}!`
  }
}
```

The `self` parameter's type is inferred from the `impl` block. No annotation needed.

## Pipes

Impl-block functions are pipe-friendly. `self` is always the first argument:

```floe
user |> display           // User.display(user)
user |> greet("Hello")    // User.greet(user, "Hello")
```

The same method also supports dot syntax: `user.display()` and `user |> display` call the same implementation. Neither introduces a class. Pipes compose calls without OOP:

```floe
const message = user
  |> greet("Hi")
  |> String.toUpperCase
```

On a struct or enum, `user.display()`, `User.display(user)` and `user |> display` select the same method. The receiver is evaluated once. A method doesn't define a free function: `display(user)` needs its own declaration. A callable field wins on dot calls. Use pipes for trait methods and extensions on primitives and collections.

## Generic owners and associated functions

An `impl` repeats the struct or enum's type parameters. A method can add its own, like `U` below. Without `self`, a function belongs to the type: call `Box.new(21)`, not `box.new(21)`.

```floe
export struct Box<T> { value: T }
export impl Box<T> {
    fn new(value: T): Box<T> { Box { value } }
    fn get(self): T { self.value }
    fn map<U>(self, f: (T) -> U): Box<U> { Box { value: f(self.value) } }
}

const box = Box.new(21)
const doubled = box.map((n) => n * 2)
const answer = doubled.get()
```

Floe calls standalone functions; instances are plain objects with no prototype changes. Export the struct and its methods to give TypeScript callers a value like `Box.get(box)` alongside the `Box<T>` type. Use `export fn` for individual methods or `export impl` for the whole block. Import the struct to use its exported methods; `import { for User }` imports extensions separately.

Enums support the same inherent methods and associated functions. Qualify variants to distinguish enums that reuse a variant name:

```floe
export enum Status { Pending, Failed(string) }
impl Status {
    export fn isTerminal(self): boolean {
        match self { Status.Pending -> false, Status.Failed(_) -> true }
    }
}

const inspect = Status.isTerminal
const failed = Status.Failed("Payment declined")
const terminal = inspect(failed)
```

`Owner.method` is a first-class **unbound** function: its first argument remains `self`. Passing it to a callback or storing it does not bind an instance. Generic references specialize independently at each call; generic factory and method results can chain directly, such as `Box.new(20).map((n) => n + 1).get()`. Accessing `instance.method` without calling it does not create a bound function.

An exported enum also provides TypeScript callers with an owner value containing its variants and public methods: `Status.Pending`, `Status.Failed("reason")`, and `Status.isTerminal(status)`. Internal methods are not properties of that public value.


Impl blocks work with generic types:

```floe
impl Array<User> {
  fn adults(self): Array<User> {
    self |> Array.filter(.age >= 18)
  }
}

users |> adults  // only adult users
```

## Importing Impl-Block Functions

When impl-block functions are defined in a different file from the type, use `import { for Type }`:

```floe
// Import specific impl-block functions by type
import { for User } from "./user-helpers"
import { for Array, for Map } from "./collections"

// Mix with regular imports
import { Todo, Filter, for Array, for string } from "./todo"
```

`import { for Type }` brings all exported impl-block functions for that type from the imported file. For generic types, use the base type only (no type params) -- `import { for Array }` brings all `impl Array<T>` extensions.

The same `for` prefix is required for [traits](/docs/guide/traits/). A trait is behaviour, not data, so it must be imported like a impl-block rather than like a type:

```floe
// ❌ error -- traits require the `for` prefix
import { SnippetRepository } from "./repositories"

// ✅ correct
import { for SnippetRepository } from "./repositories"
```

Importing a type still auto-imports its impl-block functions from the same file. The `import { for Type }` syntax is for cross-file impl-blocks and trait contracts.

## Real-World Example

From the todo app, validating input strings and filtering todos:

```floe
impl string {
  export fn validate(self): Validation {
    const trimmed = self |> trim
    const len = trimmed |> String.length
    match len {
      0 -> Empty,
      1 -> TooShort,
      _ -> match len > 100 {
        true -> TooLong,
        false -> Valid(trimmed),
      },
    }
  }
}

impl Array<Todo> {
  export fn filterBy(self, f: Filter): Array<Todo> {
    match f {
      All -> self,
      Active -> self |> filter(.done == false),
      Completed -> self |> filter(.done == true),
    }
  }

  export fn remaining(self): number {
    self
      |> filter(.done == false)
      |> length
  }
}
```

Then import them in another file:

```floe
import { Todo, Filter } from "./types"
import { for string, for Array } from "./todo"

const visible = todos |> filterBy(filter)
const remaining = todos |> remaining
```

## Export

Impl-block functions can be exported by placing `export` before `fn` inside the block:

```floe
impl User {
  export fn display(self): string {
    `${self.name} (${self.age})`
  }
}
```

Prefix the whole block with `export` to export every method at once. This is the natural shape for trait implementations, where all methods are part of the contract:

```floe
export impl Display for User {
  fn display(self): string {
    `${self.name} (${self.age})`
  }
}
```

Per-method `export` is useful for plain `impl` blocks where only some methods should be public. Block-level `export` keeps trait implementations tidy.

## Rules

1. Use `self` first for instance methods. Omit it for associated functions.
2. No `this`, no implicit context
3. Multiple `impl` blocks per type are allowed, even across files
4. Compiles to standalone TypeScript functions (no classes)

## What It Compiles To

```floe
impl User {
  fn display(self): string {
    `${self.name} (${self.age})`
  }
}
```

Becomes:

```typescript
function User__display(self: User): string {
  return `${self.name} (${self.age})`;
}
```

No class wrappers, no prototype chains. Plain functions.

## Traits

Impl blocks can also implement [traits](/docs/guide/traits/) -- behavioral contracts that ensure a type provides specific methods. See the [Traits](/docs/guide/traits/) guide for details.
