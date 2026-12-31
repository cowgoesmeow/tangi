---
title: Migrating from TypeScript
---

Tangi is designed to be familiar to TypeScript developers.

## What Stays the Same

- Import/export syntax
- Template literals
- JSX
- Async (via `|> await` instead of keywords; return type is `Promise<T>`, or use `async fn f(): T { ... }` sugar)
- Type annotations
- Generics

## What Changes

| TypeScript | Tangi | Example |
|---|---|---|
| `function` | `fn` | `fn greet(name: string): string { ... }` |
| `: ReturnType` | `: ReturnType` | `fn add(a: number, b: number): number { ... }` |
| `.filter().map()` | `\|> filter \|> map` | `items \|> filter(.active) \|> map(.name)` |
| `let` / `const` | `let` / `const` | `let` is mutable and allowed only inside function bodies |
| `===` | `==` | `==` compiles to `===` |
| `switch` | `match` | Exhaustive, no fall-through |
| `try/catch` | Untrusted imports (default) | `import { parseYaml } from "yaml-lib"` (auto-wrapped in Result) |
| `{x && <Comp />}` | `Option.map` | `{x \|> Option.map((v) => <Comp v={v} />)}` |
| `T \| null` | `T \| null` | `null` is present; `Option.fromNullable` deliberately collapses it |
| `throw` | `Result<T, E>` | `Ok(value)` / `Err(error)` |
| `async`/`await` | `\|> await` + `async fn` | `async fn f(): T { ... }` or `fn f(): Promise<T> { ... }`; call with `expr \|> await` |

## What's Removed

| Feature | Why | Alternative |
|---------|-----|-------------|
| `var` | Function-scoped bindings | `const`, or function-local `let` |
| `class` | Complex inheritance hierarchies | Functions + records |
| `this` | Implicit context bugs | Explicit parameters |
| `any` | Type safety escape | `unknown` + narrowing |
| `undefined` literal/type | Explicit absence handling | `Option<T>` with `Some` / `None`; `T \| null` stays nullable |
| TypeScript runtime `enum` | Runtime objects are unnecessary | Tangi `enum` with tagged constructors |
| `interface` | Redundant | `type` |
| `switch` | No exhaustiveness, fall-through | `match` |
| `for` / `while` | Mutation-heavy | Pipes + map/filter/reduce |
| `throw` | Invisible error paths | `Result<T, E>` |
| `return` | Implicit returns | Last expression is the return value |

## Migrating Older Tangi Syntax

This is a clean syntax cutover; old declarations and closure arrows are not aliases.

| Before | Now |
|---|---|
| `let add(x: number) -> number = { x + 1 }` | `fn add(x: number): number { x + 1 }` |
| `let answer = 42` | `const answer = 42` |
| `(x) -> x + 1` | `(x) => x + 1` |
| `async let load() -> T = { ... }` | `async fn load(): T { ... }` |

Apply the same `fn` signature to exported functions, generic functions, and methods
in `trait` and `impl` blocks. Omit `: T` when the result should be inferred;
keep braces around named-function bodies. Trait signatures without a default body
use `fn method(self): T`.

Keep `->` in match arms and function types: `Some(x) -> x` and
`type Transform = (number) -> number` do not change. Ordinary function values
still work: `const transform: Transform = (x) => x + 1`.

Use `let` only for mutable locals inside function bodies, with standalone
`name = expression` statements. A `const` binding, parameter, field or array element
is not an assignment target. See [mutable locals and function values](/docs/guide/functions/#mutable-locals-and-function-values)
for a complete function-value reassignment example.

Tangi separates structural aliases from nominal data:

- `type Name = RHS` names an existing **structural** type: record shapes, function types, generic applications, intersections, `typeof`, nullable types and `OneOf<"a", "b">` string unions.
- `struct Name<T> { field: T }` declares a **nominal record**, constructed with `Name { field: value }`. There is no `=`.
- `enum Name<T> { A, B(T), C { value: T }, }` declares **nominal variants**, separated by commas. A single-variant wrapper is `enum Id { Id(string), }`.
- `brand Name = string` gives a string its own identity. Place `#[opaque]` before a brand, struct or enum to restrict construction and representation access to its module.

**Upgrading from 0.35:** old `type` records and tagged sums must become `struct` and `enum`, not structural aliases. Rename old `typealias` to `type`, and inherent `for Foo` blocks to `impl Foo`. Trait implementations (`impl Trait for Foo`) and imports (`import { for Foo }`) do not change. There are no legacy syntax aliases.

Preview the explicit one-time source migration with `tangi migrate --from-035 --dry-run <path>`, then run `tangi migrate --from-035 <path>`. Review the changes before formatting. Run this once, only on original 0.35 `.tg` files: `type A = { ... }` is valid in both versions and the migration treats it as an old nominal record.

The migration qualifies resolvable local inherent struct calls: `display(user)` becomes `User.display(user)`, and an associated `create()` becomes `User.create()`. Existing qualified calls remain unchanged. Ordinary functions, imports, lexical bindings, trait methods and nonstruct extensions keep their calling convention. If multiple local structs own the same bare method name, migration stops before writing any file and lists explicit qualifications; choose the intended owner and rerun. A binding that shadows the required owner also needs a manual rename or qualification. Dry-run performs the same resolution and ambiguity checks without changing files. Run `tangi check` afterward, especially for imported methods and method values that need manual qualification.

Aliases must expand to a finite type. For recursive records, use a nominal definition such as `struct Tree { children: Array<Tree> }`.

## Incremental Adoption

Tangi compiles to `.ts/.tsx`, so you can adopt it file by file. Write new files as `.tg`, compile them alongside your existing `.ts` files, and your build tool (Vite, Next.js) treats the output as normal TypeScript.

## Tested 0.26 recipes

The [migration cookbook](/docs/guide/migration-cookbook/) pairs complete TypeScript
and Tangi implementations, including an async filesystem boundary and consumer
tests for success and rejection. The [backend tutorial](/docs/guide/backend-tutorial/)
builds an exhaustive request handler, connects it to Bun HTTP, and describes the
deployment artifact and rollback boundary. Keep unsupported framework code in
TypeScript rather than weakening a migration's types or changing execution order.
