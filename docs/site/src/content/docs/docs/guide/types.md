---
title: Types
---

## Primitives

```tangi
const name: string = "Alice"
const age: number = 30
const active: boolean = true
```

## Declaring Types

Tangi separates structural aliases from nominal data:

- `type Name = RHS` names an existing **structural** type: record shapes, function types, generic applications, intersections, `typeof`, nullable types and `OneOf<"a", "b">` string unions.
- `struct Name<T> { field: T }` declares a **nominal record**, constructed with `Name { field: value }`. There is no `=`.
- `enum Name<T> { A, B(T), C { value: T }, }` declares **nominal variants**, separated by commas. A single-variant wrapper is `enum Id { Id(string), }`.
- `opaque type Name = string` brands a structural representation; `opaque struct` and `opaque enum` hide nominal fields and constructors outside the defining module.

**Upgrading from 0.35:** old `type` records and tagged sums must become `struct` and `enum`, not structural aliases. Rename old `typealias` to `type`, and inherent `for Foo` blocks to `impl Foo`. Trait implementations (`impl Trait for Foo`) and imports (`import { for Foo }`) do not change. There are no legacy syntax aliases.

Preview the explicit one-time source migration with `tangi migrate --from-035 --dry-run <path>`, then run `tangi migrate --from-035 <path>`. Review the changes before formatting. Run this once, only on original 0.35 `.tg` files: `type A = { ... }` is valid in both versions and the migration treats it as an old nominal record.

Aliases must expand to a finite type. For recursive records, use a nominal definition such as `struct Tree { children: Array<Tree> }`.

## Records

```tangi
struct User {
  name: string,
  email: string,
  age: number,
}
```

Construct records with **brace form**, `Type { field: value, ... }`:

```tangi
const user = User { name: "Alice", email: "a@b.com", age: 30 }
```

Brace form resolves the type name in the **type namespace** only. Paren-form
construction (`User(...)`) is reserved for the **value namespace** — functions,
variant constructors, opaque-module helpers — so a TypeScript-imported
`function User` and `interface User` from the same module never collide.

Field punning works for record literals: `{ name }` and `{ name: }` both
desugar to `{ name: name }`.
When a required field is missing, the checker points out same-named bindings you can use as shorthand. For misspellings it suggests only fields not already supplied.

```tangi
const name = "Alice"
const email = "a@b.com"
const age = 30
const user = User { name, email, age }
```

Update with spread — explicit fields first, `..base` last, explicit wins:

```tangi
const updated = User { age: 31, ..user }
```

A spread can supply part of a record. Give the remaining required fields
explicitly. Overriding a field is an ordinary update; it leaves the original
unchanged. A callback field also supplies the types for destructured parameters:

```tangi
struct Row { points: number }
struct Rule { label: string, score: (Row) -> number }
const base = Rule { label: "score", score: ({ points }) => points }
const bonus = Rule { score: ({ points }) => points + 2, ..base }
```

Two types with identical fields are NOT interchangeable. `User` is not `Product` even if both have `name: string`.

### Default Field Values

Fields with defaults can be omitted when constructing:

```tangi
struct Config {
  baseUrl: string,
  timeout: number = 5000,
  retries: number = 3,
}

const c = Config { baseUrl: "https://api.com" }
// timeout is 5000, retries is 3
```

Rules:
- Defaults must be compile-time constants or constructors (no function calls)
- Required fields (no default) must come before defaulted fields

### Record Composition

Include fields from other record types using spread syntax:

```tangi
struct BaseProps {
  className: string,
  disabled: boolean,
}

struct ButtonProps {
  ...BaseProps,
  onClick: () -> (),
  label: string,
}
// ButtonProps has: className, disabled, onClick, label
```

Multiple spreads are allowed:

```tangi
struct A { x: number }
struct B { y: string }
struct C { ...A, ...B, z: boolean }
```

Spreads work with generic types and `typeof`, including npm imports:

```tangi
import { tv, VariantProps } from "tailwind-variants"

const cardVariants = tv({ base: "rounded-xl", variants: { padding: { sm: "p-4" } } })

struct CardProps {
  ...VariantProps<typeof cardVariants>,
  className: string,
}
```

Rules:
- Spread can reference a record type or a generic/foreign type
- Field name conflicts between spreads or with direct fields are compile errors
- The resulting type compiles to a TypeScript intersection

## Tagged Sums

Nominal enums use comma-separated variants inside braces. Positional fields use `( )`, named fields use `{ }`:

```tangi
enum Color { Red, Green, Blue, Custom { r: number, g: number, b: number }, }

enum Shape { Circle(number), Rect(number, number), Point, }
```

`tangi fmt` formats enum bodies with comma-separated variants. Single-variant wrappers use the same enum syntax.

`enum` declares fresh constructors. Structural string-literal unions use `type Method = OneOf<"GET", "POST">`.

### Qualified Variants

Use `Type.Variant` to qualify which sum a variant belongs to:

```tangi
enum Filter { All, Active, Completed, }

const f = Filter.All
const g = Filter.Active
setFilter(Filter.Completed)
```

When two sums share a variant name, the compiler requires qualification:

```tangi
enum Color { Red, Green, Blue, }
enum Light { Red, Yellow, Green, }

const c = Red
// Error: variant `Red` is ambiguous — defined in both `Color` and `Light`
// Help: use `Color.Red` or `Light.Red`

const c = Color.Red   // OK
const l = Light.Red   // OK
```

Unambiguous variants can still be used bare. In match arms, bare variants always work because the type is known from the match subject:

```tangi
match filter {
  All -> showAll(),
  Active -> showActive(),
  Completed -> showCompleted(),
}
```

### Variant Constructors as Functions

Non-unit variants (variants with fields) can be used as function values by referencing them without arguments:

```tangi
enum SaveError { Validation { errors: Array<string> }, Api { message: string }, }

// Bare variant name becomes an arrow function
const toValidation = Validation
// Equivalent to: (errors) => Validation(errors: errors)

// Qualified syntax works too
const toApi = SaveError.Api

// Most useful with higher-order functions like mapErr:
result |> Result.mapErr(Validation)
```

Unit variants (no fields) are values, not functions.

## Result and Option

`Result` and `Option` are built-in tagged sums:

```tangi
// Equivalent to:  enum Option<T> { Some(T), None, }
// Equivalent to:  enum Result<T, E> { Ok(T), Err(E), }
```

### Result

For operations that can fail:

```tangi
const result = Ok(42)
const error = Err("something went wrong")
```

TypeScript consumers can accept a `Result<number, Error>` as
`{ ok: true; value: number } | { ok: false; error: Error }`, or omit the
failure payload with `{ ok: false }`. Modern `Error` types may include optional
`cause: unknown` metadata; forwarding does not require reading that metadata.
The TypeScript boundary still checks both payloads and any required extra fields.
This input compatibility does not make an unknown payload returned by TypeScript
safe to read: validate it in a typed TypeScript wrapper first.

### Option

For values that may be absent:

```tangi
const found = Some("hello")
const missing = None
```

`None` is undefined-only absence. Null is a singleton type and literal:
write `string | null` for a nullable string and `Option<string | null>` when
it may also be absent. `Some(null)` is present; mapping it passes null to the
callback. `Option.fromNullable` deliberately collapses null to `None`, while
`Option.toNullable` sends absence as null. Neither restores a lost distinction.
Undefined is not a source type or expression.

Because `Some` erases to its payload, undefined-capable payloads such as
`Some(None)` are rejected. Wrap nested optional data in a record or tagged union.

### Settable

`Settable<T>` is a three-state type for partial updates. In a PATCH API, you need to distinguish between "set this field to a value", "clear this field to null", and "don't touch this field". TypeScript's `Partial<T>` can't tell the difference between "set to undefined" and "not provided".

Choose this type explicitly for patch intent, not for ordinary nullable reads.
Its `Value` payload must exclude both null and undefined-capable values; those
would collide with `Clear` and `Unchanged`.

```tangi,ignore
enum Settable<T> { Value(T), Clear, Unchanged, }
```

Use it with default field values so callers only specify what they're changing:

```tangi
struct UpdateUser {
  name: Settable<string> = Unchanged,
  email: Settable<string> = Unchanged,
  avatar: Settable<string> = Unchanged,
}

// Set name, clear avatar, leave email alone
const patch = UpdateUser { name: Value("Ryan"), avatar: Clear }
```

#### What it compiles to

Defaulted `Settable` fields have special codegen. A literal `Unchanged` supplied to a field with a default is **omitted entirely** from the output object:

| Tangi | TypeScript output |
|------|-------------------|
| `Value("Ryan")` | `"Ryan"` |
| `Clear` | `null` |
| `Unchanged` | *(key omitted)* |

So `UpdateUser { name: Value("Ryan"), avatar: Clear }` compiles to `{ name: "Ryan", avatar: null }` -- no `email` key at all.

A required field (without a default) keeps its key: `struct RequiredUpdate { name: Settable<string> }` and `RequiredUpdate { name: Unchanged }` emit `{ name: undefined }`. The generated TypeScript key remains required, even though its value can be `undefined`. JSON serialization omits that value, but `Object.hasOwn` still sees the key.

### The `?` Operator

Propagate errors concisely:

```tangi
fn getUsername(id: string): Result<string, Error> {
  const user = fetchUser(id)?   // returns Err early if it fails
  Ok(user.name)
}
```

## Newtypes

Single-variant wrappers that are distinct at compile time but erase at runtime:

```tangi
enum UserId { UserId(string), }
enum PostId { PostId(string), }

// Both strings at runtime, but can't be mixed up at compile time
```

The constructor name typically matches the type name — that is the idiomatic form.

## Opaque Types

Types where only the defining module can see the internal structure:

```tangi
opaque enum Email { Email(string), }

// Only this module can construct/destructure Email values
```

## Function-Type Aliases

Name a function type to use it in records or generics. Parameter labels are optional documentation:

```tangi
type Handler = (req: Request) -> Promise<Response>
type Predicate<T> = (T) -> boolean

struct Button {
  label: string,
  onClick: () -> (),
  onSubmit: (form: FormData) -> (),
}
```

Labels never affect structural assignability — `(x: Int) -> Int`, `(y: Int) -> Int`, and `(Int) -> Int` are all the same type. Add labels when the name carries meaning (DDD-style workflow types, multi-param callbacks); skip them when the position is obvious.

## Tuple Types

Anonymous lightweight product types:

```tangi
const point: (number, number) = (10, 20)

fn divmod(a: number, b: number): (number, number) {
  (a / b, a % b)
}

const (q, r) = divmod(10, 3)
```

Tuples compile to TypeScript readonly tuples: `(number, string)` becomes `readonly [number, string]`.

## Structural TypeScript Types

When bridging to TypeScript libraries, two utility types cover the structural operators TS uses that have no nominal equivalent in Tangi:

```tangi
type HttpMethod = OneOf<"GET", "POST", "PUT", "DELETE">
type CardProps = Intersect<VariantProps<typeof cardVariants>, { className: string }>
```

- `OneOf<A, B, ...>` compiles to `A | B | ...`
- `Intersect<A, B, ...>` compiles to `A & B & ...`

Alias existing TypeScript types with plain `=`:

```tangi
type DivProps = ComponentProps<"div">
type PartialUser = Partial<User>
```

String-literal unions work with exhaustive matching:

```tangi
fn describe(method: HttpMethod): string {
    match method {
        "GET" -> "fetching",
        "POST" -> "creating",
        "PUT" -> "updating",
        "DELETE" -> "removing",
    }
}
```

For your own data, prefer tagged sums (`enum Method { Get, Post, }`). Reach for `OneOf<>` and `Intersect<>` when you need the structural shapes TypeScript libraries hand you.

## Common Errors

| Code | Trigger | Fix |
|---|---|---|
| `E202` | Inline record in a function signature | Name the type: `struct Arg { ... }` then `fn f(x: Arg): ...` |

## Differences from TypeScript

| TypeScript | Tangi equivalent |
|------------|----------------|
| `any` | `unknown` + narrowing |
| `T \| null`, `T \| undefined` | `T \| null`, `Option<T>` respectively |
| `enum` | Tagged sums |
| `interface` | structural `type`, or nominal `struct` |
| `"a" \| "b"` | `OneOf<"a", "b">` |
| `A & B` | `Intersect<A, B>` (or record spread) |
| `(x: T) => U` (in types) | `(T) -> U` |
