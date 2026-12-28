---
title: Types
---

## Primitives

```floe
const name: string = "Alice"
const age: number = 30
const active: boolean = true
```

## Declaring Types

Floe has two type-declaration keywords:

- `type` declares a **nominal** type — a brand-new identity distinct from anything else. Use it for records, tagged sums, and newtypes.
- `typealias` names an existing **structural** shape. The alias and its RHS are interchangeable; nothing new is created. Use it for function types, generic applications, intersections, `typeof`, and shape-only record aliases.

Aliases must expand to a finite type. Direct and indirect alias cycles such as `typealias Tree = Array<Tree>` produce **E001**. For recursive data, use a nominal definition such as `type Tree = { children: Array<Tree> }`.

The RHS shape determines what you can use under each keyword:

| RHS | `type` | `typealias` |
|---|---|---|
| `{ field: T, ... }` | Nominal record | Structural record alias |
| `A \| B \| ...` constructors | Tagged sum | Error — tagged unions need nominal identity |
| `Name(T)` | Newtype | Error — newtypes need nominal identity |
| `(T, ...) -> Ret` | Error — function types have no nominal identity | Function-type alias |
| `A & B` | Error — intersections are structural | Structural intersection |
| `typeof value` | Error — `typeof` is structural | Structural `typeof` alias |
| `Partial<T>` / `ReturnType<...>` / any generic | Error — generic applications are structural | TS utility alias (pass-through) |

If you need nominal identity around a structural shape (e.g. a `HashedPassword` wrapping a `string`), use `opaque type` — it is the explicit way to brand a structural type as nominal.

## Records

```floe
type User = {
  name: string,
  email: string,
  age: number,
}
```

Construct records with **brace form**, `Type { field: value, ... }`:

```floe
const user = User { name: "Alice", email: "a@b.com", age: 30 }
```

Brace form resolves the type name in the **type namespace** only. Paren-form
construction (`User(...)`) is reserved for the **value namespace** — functions,
variant constructors, opaque-module helpers — so a TypeScript-imported
`function User` and `interface User` from the same module never collide.

Field punning works for record literals: `{ name }` and `{ name: }` both
desugar to `{ name: name }`.
When a required field is missing, the checker points out same-named bindings you can use as shorthand. For misspellings it suggests only fields not already supplied.

```floe
const name = "Alice"
const email = "a@b.com"
const age = 30
const user = User { name, email, age }
```

Update with spread — explicit fields first, `..base` last, explicit wins:

```floe
const updated = User { age: 31, ..user }
```

A spread can supply part of a record. Give the remaining required fields
explicitly. Overriding a field is an ordinary update; it leaves the original
unchanged. A callback field also supplies the types for destructured parameters:

```floe
type Row = { points: number }
type Rule = { label: string, score: (Row) -> number }
const base = Rule { label: "score", score: ({ points }) => points }
const bonus = Rule { score: ({ points }) => points + 2, ..base }
```

Two types with identical fields are NOT interchangeable. `User` is not `Product` even if both have `name: string`.

### Default Field Values

Fields with defaults can be omitted when constructing:

```floe
type Config = {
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

```floe
type BaseProps = {
  className: string,
  disabled: boolean,
}

type ButtonProps = {
  ...BaseProps,
  onClick: () -> (),
  label: string,
}
// ButtonProps has: className, disabled, onClick, label
```

Multiple spreads are allowed:

```floe
type A = { x: number }
type B = { y: string }
type C = { ...A, ...B, z: boolean }
```

Spreads work with generic types and `typeof`, including npm imports:

```floe
import { tv, VariantProps } from "tailwind-variants"

const cardVariants = tv({ base: "rounded-xl", variants: { padding: { sm: "p-4" } } })

type CardProps = {
  ...VariantProps<typeof cardVariants>,
  className: string,
}
```

Rules:
- Spread can reference a record type or a generic/foreign type
- Field name conflicts between spreads or with direct fields are compile errors
- The resulting type compiles to a TypeScript intersection

## Tagged Sums

Discriminated unions with nominal variants. The leading `|` is optional. Positional fields use `( )`, named fields use `{ }`:

```floe
type Color =
  | Red
  | Green
  | Blue
  | Custom { r: number, g: number, b: number }

type Shape = Circle(number) | Rect(number, number) | Point
```

`floe fmt` keeps the whole declaration on one line when it fits within the 100-column line width; otherwise it splits every variant onto its own `|` line. Single-variant newtypes and short enums stay inline.

`|` at the top level of a `type` declaration always declares fresh constructors. If you want a structural string union instead, use `OneOf<>`.

### Qualified Variants

Use `Type.Variant` to qualify which sum a variant belongs to:

```floe
type Filter = All | Active | Completed

const f = Filter.All
const g = Filter.Active
setFilter(Filter.Completed)
```

When two sums share a variant name, the compiler requires qualification:

```floe
type Color = Red | Green | Blue
type Light = Red | Yellow | Green

const c = Red
// Error: variant `Red` is ambiguous — defined in both `Color` and `Light`
// Help: use `Color.Red` or `Light.Red`

const c = Color.Red   // OK
const l = Light.Red   // OK
```

Unambiguous variants can still be used bare. In match arms, bare variants always work because the type is known from the match subject:

```floe
match filter {
  All -> showAll(),
  Active -> showActive(),
  Completed -> showCompleted(),
}
```

### Variant Constructors as Functions

Non-unit variants (variants with fields) can be used as function values by referencing them without arguments:

```floe
type SaveError =
    | Validation { errors: Array<string> }
    | Api { message: string }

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

```floe
// Equivalent to:  type Option<T> = Some(T) | None
// Equivalent to:  type Result<T, E> = Ok(T) | Err(E)
```

### Result

For operations that can fail:

```floe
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

```floe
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

```floe,ignore
type Settable<T> = Value(T) | Clear | Unchanged
```

Use it with default field values so callers only specify what they're changing:

```floe
type UpdateUser = {
  name: Settable<string> = Unchanged,
  email: Settable<string> = Unchanged,
  avatar: Settable<string> = Unchanged,
}

// Set name, clear avatar, leave email alone
const patch = UpdateUser { name: Value("Ryan"), avatar: Clear }
```

#### What it compiles to

Defaulted `Settable` fields have special codegen. A literal `Unchanged` supplied to a field with a default is **omitted entirely** from the output object:

| Floe | TypeScript output |
|------|-------------------|
| `Value("Ryan")` | `"Ryan"` |
| `Clear` | `null` |
| `Unchanged` | *(key omitted)* |

So `UpdateUser { name: Value("Ryan"), avatar: Clear }` compiles to `{ name: "Ryan", avatar: null }` -- no `email` key at all.

A required field (without a default) keeps its key: `type RequiredUpdate = { name: Settable<string> }` and `RequiredUpdate { name: Unchanged }` emit `{ name: undefined }`. The generated TypeScript key remains required, even though its value can be `undefined`. JSON serialization omits that value, but `Object.hasOwn` still sees the key.

### The `?` Operator

Propagate errors concisely:

```floe
fn getUsername(id: string): Result<string, Error> {
  const user = fetchUser(id)?   // returns Err early if it fails
  Ok(user.name)
}
```

## Newtypes

Single-variant wrappers that are distinct at compile time but erase at runtime:

```floe
type UserId = UserId(string)
type PostId = PostId(string)

// Both strings at runtime, but can't be mixed up at compile time
```

The constructor name typically matches the type name — that is the idiomatic form.

## Opaque Types

Types where only the defining module can see the internal structure:

```floe
opaque type Email = Email(string)

// Only this module can construct/destructure Email values
```

## Function-Type Aliases

Name a function type to use it in records or generics. Parameter labels are optional documentation:

```floe
typealias Handler = (req: Request) -> Promise<Response>
typealias Predicate<T> = (T) -> boolean

type Button = {
  label: string,
  onClick: () -> (),
  onSubmit: (form: FormData) -> (),
}
```

Labels never affect structural assignability — `(x: Int) -> Int`, `(y: Int) -> Int`, and `(Int) -> Int` are all the same type. Add labels when the name carries meaning (DDD-style workflow types, multi-param callbacks); skip them when the position is obvious.

## Tuple Types

Anonymous lightweight product types:

```floe
const point: (number, number) = (10, 20)

fn divmod(a: number, b: number): (number, number) {
  (a / b, a % b)
}

const (q, r) = divmod(10, 3)
```

Tuples compile to TypeScript readonly tuples: `(number, string)` becomes `readonly [number, string]`.

## Structural TypeScript Types

When bridging to TypeScript libraries, two utility types cover the structural operators TS uses that have no nominal equivalent in Floe:

```floe
typealias HttpMethod = OneOf<"GET", "POST", "PUT", "DELETE">
typealias CardProps = Intersect<VariantProps<typeof cardVariants>, { className: string }>
```

- `OneOf<A, B, ...>` compiles to `A | B | ...`
- `Intersect<A, B, ...>` compiles to `A & B & ...`

Alias existing TypeScript types with plain `=`:

```floe
typealias DivProps = ComponentProps<"div">
typealias PartialUser = Partial<User>
```

String-literal unions work with exhaustive matching:

```floe
fn describe(method: HttpMethod): string {
    match method {
        "GET" -> "fetching",
        "POST" -> "creating",
        "PUT" -> "updating",
        "DELETE" -> "removing",
    }
}
```

For your own data, prefer tagged sums (`type Method = Get | Post`). Reach for `OneOf<>` and `Intersect<>` when you need the structural shapes TypeScript libraries hand you.

## Common Errors

| Code | Trigger | Fix |
|---|---|---|
| `E201` | Bare string-literal union (`type M = "a" \| "b"`) | Use `OneOf<"a", "b">` |
| `E202` | Inline record in a function signature | Name the type: `type Arg = { ... }` then `fn f(x: Arg): ...` |

## Differences from TypeScript

| TypeScript | Floe equivalent |
|------------|----------------|
| `any` | `unknown` + narrowing |
| `T \| null`, `T \| undefined` | `T \| null`, `Option<T>` respectively |
| `enum` | Tagged sums |
| `interface` | `type` |
| `"a" \| "b"` | `OneOf<"a", "b">` |
| `A & B` | `Intersect<A, B>` (or record spread) |
| `(x: T) => U` (in types) | `(T) -> U` |
