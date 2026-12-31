---
title: Types Reference
---

## Primitive Types

| Type | Description | Example |
|------|-------------|---------|
| `string` | Text | `"hello"` |
| `number` | Integer or float | `42`, `3.14` |
| `boolean` | Boolean | `true`, `false` |

## Built-in Generic Types

| Type | Description |
|------|-------------|
| `Result<T, E>` | Success (`Ok(T)`) or failure (`Err(E)`) |
| `Option<T>` | Present (`Some(T)`) or absent (`None`) |
| `Settable<T>` | Three-state: `Value(T)`, `Clear`, or `Unchanged` (for partial updates) |
| `Array<T>` | Ordered collection |
| `Map<K, V>` | Immutable key-value map |
| `Set<T>` | Immutable unique collection |
| `Promise<T>` | Async value |
| `JSX.Element` | React JSX element |

For patch records, declare `label: Settable<string> = Unchanged` to omit the key
when the value is `Unchanged`, including values supplied at runtime. In a spread
update this preserves the previous label. `Clear` writes `null`, and `Value("")`
writes an empty string. Without the default the key is required.

## Type Declarations

Tangi separates structural aliases from nominal data:

- `type Name = RHS` names an existing **structural** type: record shapes, function types, generic applications, intersections, `typeof`, nullable types and `OneOf<"a", "b">` string unions.
- `struct Name<T> { field: T }` declares a **nominal record**, constructed with `Name { field: value }`. There is no `=`.
- `enum Name<T> { A, B(T), C { value: T }, }` declares **nominal variants**, separated by commas. A single-variant wrapper is `enum Id { Id(string), }`.
- `brand Name = string` gives a string its own identity. Place `#[opaque]` before a brand, struct or enum to restrict construction and representation access to its module.

**Upgrading from 0.35:** old `type` records and tagged sums must become `struct` and `enum`, not structural aliases. Rename old `typealias` to `type`, and inherent `for Foo` blocks to `impl Foo`. Trait implementations (`impl Trait for Foo`) and imports (`import { for Foo }`) do not change. There are no legacy syntax aliases.

Preview the explicit one-time source migration with `tangi migrate --from-035 --dry-run <path>`, then run `tangi migrate --from-035 <path>`. Review the changes before formatting. Run this once, only on original 0.35 `.tg` files: `type A = { ... }` is valid in both versions and the migration treats it as an old nominal record.

Aliases must expand to a finite type. For recursive records, use a nominal definition such as `struct Tree { children: Array<Tree> }`.

## Brands, inputs and updates

Give each ID its own type so a call cannot mistake an order number for a customer number. Check raw values once, before placing them in a record.

```tangi
export brand OrderId = number
#[validate((n) => n > 0, message: "Expected a positive quantity")]
export brand Quantity = number

#[derive(Eq, Patch)]
#[patch(only: [quantity])]
export struct Order {
    id: OrderId,
    quantity: Quantity,
    rush: boolean = false,
}
```

`OrderId(7)` returns an ID directly. `Quantity(3)` returns a `Result`. Use a named predicate for a shared rule, `Result<(), E>` for a typed error or an async check for a remote decision. Repeated checks run in order and stop at the first rejection. To test a validator, generate primitive inputs in a property and assert what the real constructor returns.

Use `Order.Input` before construction and `Order` afterwards. An input may omit `rush`; an initialized order always has it. A default may refer to earlier fields through `self`. To use an all-default struct as a fallback, call `Option.unwrapOrDefault` so defaults run only for `None`.

`saved == edited` tests identity; `saved.eq(edited)` tests contents. `saved.diff(edited)` computes an `Order.Patch`. `saved.patch(changes)` changes only selected fields, leaving the original untouched. Omission and `Unchanged` preserve values. `Clear` is for clearable fields only. Use `#[patch(nested: [address])]` to update a required record with its own patch instead of replacing it.

Use `Debug.inspect(order)` in a pipeline to see the value and source location. Mark sensitive fields with `#[sensitive]`. This controls presentation, not updates or serialization. Project a public record with `PublicOrder { ...order }` before returning data to a client.

Run `tangi expand src/orders.tg --symbol Order` to see the generated declarations. Use `#[inline]` on a small helper only as a hint: `tangi build --explain-optimizations` explains which calls changed and why; add `--json` for machine-readable decisions. Compare with `--no-optimize` before drawing conclusions about performance.

## Records

Named product types with fields:

```tangi
struct User {
  name: string,
  email: string,
  age: number,
}
```

Compiles to:

```typescript
type User = {
  name: string;
  email: string;
  age: number;
};
```

### Default Field Values

Record fields can have default values, used when the field is omitted at construction:

```tangi
struct Config {
  baseUrl: string,
  timeout: number = 5000,
  retries: number = 3,
}

const cfg = Config { baseUrl: "https://api.com" }
// timeout is 5000, retries is 3
```

### Record Composition

Include fields from other record types using `...` spread. For structural prop shapes that don't need their own nominal identity, use `type` — the spread becomes a TypeScript intersection:

```tangi
struct BaseProps {
  className: string,
  disabled: boolean,
}

type ButtonProps = {
  ...BaseProps,
  onClick: () -> (),
  label: string,
}
```

Compiles to:

```typescript
type BaseProps = { className: string; disabled: boolean };
type ButtonProps = BaseProps & { onClick: () => void; label: string };
```

Use `struct ButtonProps { ... }` for a nominal identity and `ButtonProps { ... }` construction; use `type ButtonProps = { ... }` for a structural UI prop shape.

Spreads work with generic types, `typeof`, and npm imports:

```tangi
import { tv, VariantProps } from "tailwind-variants"

const cardVariants = tv({ base: "rounded-xl", variants: { padding: { sm: "p-4" } } })

type CardProps = {
  ...VariantProps<typeof cardVariants>,
  className: string,
}
```

## Tagged Sums

Nominal enums use comma-separated variants inside braces. Positional fields use `( )`, named fields use `{ }`:

```tangi
enum Shape { Circle(number), Rectangle { width: number, height: number }, Point, }

// Inline form
enum Filter { All, Active, Completed, }
```

Compiles to a TypeScript discriminated union:

```typescript
type Shape =
  | { __tag: "Circle"; value: number }
  | { __tag: "Rectangle"; width: number; height: number }
  | { __tag: "Point" };
```

Positional: single field uses `value`, multiple use `_0`, `_1`. Named fields keep their names.

Generic constructors infer their type arguments from payloads and annotated result
types. Payloads sharing a type parameter must agree:

```tangi
enum Reply<T> { Ready(T), Missing, }
fn ready(value: string): Reply<string> { Ready(value) }
fn missing(): Reply<string> { Missing }
```

The expected result also supplies context for nested constructors and callback
payloads. A `Ready(42)` payload cannot satisfy `Reply<string>`.

## Newtypes

Single-variant wrappers that are distinct at compile time but erase to their base type at runtime:

```tangi
enum UserId { UserId(string), }
enum PostId { PostId(string), }
```

`UserId` and `PostId` are both `string` at runtime, but the compiler prevents mixing them up. The constructor name typically matches the type name.

## Opaque Types

Types where internals are hidden from other modules:

```tangi
#[opaque]
enum Email { Email(string), }
```

Only code in the module that defines `Email` can construct or destructure it. Other modules see it as an opaque blob.

## Function-Type Aliases

Structural function types. Use `->` between the parameter list and return type. Parameter labels are optional documentation:

```tangi
type Handler = (req: Request) -> Promise<Response>
type Predicate<T> = (T) -> boolean
type Reducer<S, A> = (state: S, action: A) -> S
```

Labels never affect structural assignability — `(x: Int) -> Int` is interchangeable with `(y: Int) -> Int` and with the unlabelled `(Int) -> Int`. Use them when the name carries meaning (DDD-style workflow types, multi-param callbacks); skip them when the position is obvious. LSP hover surfaces whichever form you wrote.

## Structural String-Literal Unions (`OneOf<>`)

For npm interop and config values:

```tangi
type HttpMethod = OneOf<"GET", "POST", "PUT", "DELETE">
```

Compiles to `type HttpMethod = "GET" | "POST" | "PUT" | "DELETE"`.

Match arms use string comparisons:

```tangi
match method {
    "GET" -> "fetching",
    "POST" -> "creating",
    "PUT" -> "updating",
    "DELETE" -> "removing",
}
```

Exhaustiveness is checked. Use `OneOf` rather than a bare `|` between string literals.

Literal return values are checked against the declared union, including match and
if branches. Export the aliases from Tangi rather than maintaining a TypeScript copy:

```tangi
export type CustomerImgField = OneOf<"img_url", "background_img_url">
export type CustomerImgFieldCamelCase = OneOf<"imgUrl", "backgroundImgUrl">

export fn imageKey(field: CustomerImgField): CustomerImgFieldCamelCase {
    match field {
        "img_url" -> "imgUrl",
        "background_img_url" -> "backgroundImgUrl",
    }
}
```

Unannotated literal-only branches infer a string-literal union, preserved by
exported and imported calls and generated TypeScript declarations. A branch
returning a general `string` widens the result to `string`. Ordinary string
bindings and single-string unannotated functions retain normal string inference.
An unsupported literal or general string cannot satisfy a narrower union return.

## Structural Intersections (`Intersect<>`)

Combine types structurally:

```tangi
type AdminCard = Intersect<ButtonProps, { role: "admin" }>
type CardProps = Intersect<VariantProps<typeof variants>, { className: string }>
```

Compiles to `A & B`. For Tangi-native record composition, prefer `...Spread` in a `{ }` record body.

## Type Aliases (TS utilities)

```tangi
type DivProps = ComponentProps<"div">
type PartialUser = Partial<User>
type UserKeys = Pick<User, OneOf<"name", "email">>
```

Recognized utilities pass through unchanged: `OneOf`, `Intersect`, `Partial`, `Required`, `Readonly`, `Pick`, `Omit`, `NonNullable`, `Record`, `Extract`, `Exclude`, `ReturnType`, `Parameters`, `ConstructorParameters`, `Awaited`, `InstanceType`, `Uppercase`, `Lowercase`, `Capitalize`, `Uncapitalize`.

## Type Expressions

```tangi,ignore
// Named
User
string

// Generic
Array<number>
Result<User, Error>
Option<string>

// Function (structural)
(number, number) -> number

// Tuple
(string, number)

// String literal argument (for npm interop)
ComponentProps<"div">
```

Inline record types (`{ a: T }`) are allowed inside generics and value positions but **not** directly in function signatures — that is a compile error (**E202**). Name the type instead.

## Errors

| Code | Trigger | Fix |
|---|---|---|
| `E202` | Inline record in a function signature (`fn f(x: { a: T })`) | Name the type: `struct Arg { a: T }` then `fn f(x: Arg): ...` |

## Differences from TypeScript

| TypeScript | Tangi equivalent |
|------------|----------------|
| `any` | `unknown` + pattern matching |
| `T \| null`, `T \| undefined` | `T \| null`, `Option<T>` respectively; only undefined is None |
| `enum` | Tagged sums |
| `interface` | structural `type`, or nominal `struct` |
| `void` | Unit type `()` |
| `(x: T) => U` (in types) | `(T) -> U` |
| `"a" \| "b"` (string literal union) | `OneOf<"a", "b">` |
| `A & B` | `Intersect<A, B>` (or `...Spread` in record composition) |
