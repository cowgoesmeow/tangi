---
title: Types Reference
---

## Primitive Types

| Type | Description | Example |
|------|-------------|---------|
| `string` | Text | `"hello"` |
| `number` | Integer or float | `42`, `3.14` |
| `boolean` | Boolean | `true`, `false` |
| `bigint` | Arbitrary-precision integer | `BigInt.parse("9007199254740993")` returns a Result |
| `never` | No normal completion | A throwing function |

## Built-in Generic Types

| Type | Description |
|------|-------------|
| `Result<T, E>` | Success (`Ok(T)`) or failure (`Err(E)`) |
| `Option<T>` | Present (`Some(T)`) or absent (`None`) |
| `Settable<T>` | Three-state: `Value(T)`, `Clear`, or `Unchanged` (for partial updates) |
| `Array<T>` | Ordered collection |
| `Map<K, V>` | JavaScript map; `Map.*` helpers provide copy-on-update operations |
| `Set<T>` | JavaScript set; `Set.*` helpers provide copy-on-update operations |
| `Promise<T>` | Async value |
| `JSX.Element` | React JSX element |

Use `Mutation<T>` for sparse partial updates; see the examples below.

## Type Declarations

Tangi separates structural aliases from nominal data:

- `type Name = RHS` names an existing **structural** type: record shapes, function types, generic applications, intersections, `typeof`, nullable types and `"a" | "b"` string unions.
- `struct Name<T> { field: T }` declares a **nominal record**, constructed with `Name { field: value }`. There is no `=`.
- `enum Name<T> { A, B(T), C { value: T }, }` declares **nominal variants**, separated by commas. A single-variant wrapper is `enum Id { Id(string), }`.
- `brand Name = string` gives a string its own identity. Place `#[opaque]` before a brand, struct or enum to restrict construction and representation access to its module.

**Upgrading from 0.35:** old `type` records and tagged sums must become `struct` and `enum`, not structural aliases. Rename old `typealias` to `type`, and inherent `for Foo` blocks to `impl Foo`. Trait implementations (`impl Trait for Foo`) and imports (`import { for Foo }`) do not change. There are no legacy syntax aliases.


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

`saved == edited` tests identity; `saved.eq(edited)` tests contents. `saved.patch(mutation)` applies sparse changes without editing the original. `Order.diff(saved, edited)` returns before/after history, not mutation input.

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

## Structural unions (`T | U`)

For npm interop and config values:

```tangi
type HttpMethod = "GET" | "POST" | "PUT" | "DELETE"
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

Exhaustiveness is checked. Write ordinary `T | U` unions, including string-literal unions.

Literal return values are checked against the declared union, including match and
if branches. Export the aliases from Tangi rather than maintaining a TypeScript copy:

```tangi
export type CustomerImgField = "img_url" | "background_img_url"
export type CustomerImgFieldCamelCase = "imgUrl" | "backgroundImgUrl"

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
type UserKeys = Pick<User, "name" | "email">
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
| `"a" \| "b"` (string literal union) | `"a" | "b"` |
| `A & B` | `Intersect<A, B>` (or `...Spread` in record composition) |

## Types, presence and reflection in 0.51

Records and arrays are mutable by default. `const` prevents rebinding a name;
it does not freeze the reachable object. Use a readonly literal when writes
must be rejected: `readonly { name: "Ada" }` or `readonly [1, 2]`. Readonly checking is not runtime freezing, ownership transfer,
or protection against mutation through a JavaScript alias.

Write unions directly: `type Method = "GET" | "POST"` or
`type Input = string | number`. `never` describes a computation that cannot
return normally, including `throw`; it is not `()` or missing data.

```tangi
struct Profile {
  name: string,
  nickname: Option<string>,
  note: string | null,
}
const profile = Profile { name: "Ada", note: null }
```

An Option record field may be omitted and then reads as None. Null never means
absence: the required `note` field must be provided even when its value is null.
`Some(null)` is present for `Option<T | null>`. An omitted optional construction
field and an own None in a mutation have different meanings.

```tangi
type Method = "GET" | "POST"
const keys = Type.keys<Profile>()
const methods = Type.values<Method>()
const fields = Type.fields<Profile>()
const isText = Type.is<string>("Ada")
```

`keys` contains finite field-name literals; `values` enumerates a finite literal
union. `fields` provides `name`, `optional`, `nullable`, `readonly`, and
`hasDefault` metadata. `Type.is<T>(value)` checks supported primitive/literal
types; it is not a record-schema validator. Use `parse<T>` or a codec for records.
Reflection requires a supported statically known type, not arbitrary runtime
objects or unconstrained generic parameters.

## Strict primitive parsing

`Number.parse(text)`, `Number.parseInteger(text)`, `BigInt.parse(text)`, and
`Boolean.parse(text)` return Results. Match Ok/Err or use `?` in a compatible
Result-returning function. They do not silently coerce invalid input or accept
a valid prefix followed by garbage.

```tangi
const decimal = Number.parse("12.5")
const integer = Number.parseInteger("12")
const whole = BigInt.parse("9007199254740993")
const enabled = Boolean.parse("true")
const invalid = Number.parse("12oops") // Err, not Ok(12)
```

`Number.parseInteger` rejects fractional input; Boolean parsing is strict, not
JavaScript truthiness. Avoid `parseInt`, `Number(text)`, or `Boolean(text)` when
a malformed value must remain a visible failure.

## Sparse mutations and change history

`#[derive(Patch)]` generates operations for a struct. Use `Mutation<User>`
(or the generated `User.Mutation`) for input, not a change-history object.

```tangi
#[derive(Patch)]
struct User {
  name: string,
  nickname: Option<string>,
  note: string | null,
}

const saved = User { name: "Grace", note: null }
const mutation: Mutation<User> = { name: "Ada", nickname: None }
const edited = saved.patch(mutation)
const report = saved.patchWithChanges(mutation)
const history = User.diff(saved, edited)
const codec = Codec.derive<Mutation<User>>()
```

Omitted keys leave the original field unchanged. A supplied value assigns it,
including `false`, `0`, and `""`. An own `None` clears an Option field; it is not
an omitted mutation key. Null is an ordinary assignment only for a nullable
field. Clearing a required field or assigning null to a non-nullable field is
an error. A mutation does not rerun construction defaults.

`patchWithChanges` returns `{ value, changes }`. `User.diff(before, after)` is
sparse history: each changed field contains `{ before, after }`. History is not
replayable mutation input. `FieldMutation.fromOption(value, onNone: FieldMutation.clear())`
chooses clearing on absence; use `onNone: FieldMutation.unchanged()` to preserve it.
Choose that policy explicitly rather than accidentally treating None as omission.
Use `Codec.derive<Mutation<User>>()` for mutation serialization: JSON alone
cannot preserve an own undefined clear operation.
