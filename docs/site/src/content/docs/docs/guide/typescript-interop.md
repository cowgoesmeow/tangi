---
title: TypeScript Interop
---

Tangi compiles to TypeScript. You can import TypeScript modules and npm packages directly.

## Relative TypeScript imports

Relative TypeScript and npm imports are direct calls. Their declared return
type is preserved; exceptions and rejections propagate without wrapping.

```tangi
import { getPerson } from "./person"

const person = getPerson() // TypeScript returns Person, not Result<Person, Error>
const name = person.name  // declared fields keep their types
```

`match getPerson() { Ok(p) -> ..., Err(e) -> ... }` and `getPerson()?`
are invalid unless the function actually returns a compatible `Result` (or
`Option` for `?`). A declaration is not runtime validation.

To validate local data, declare the shape and parse the returned value explicitly:

```tangi
import { getPerson } from "./person"
struct Person { name: string, age: number }

fn checkedName(): Result<string, Error> {
  const person = parse<Person>(getPerson())?
  Ok(person.name)
}
```

`parse` returns a `Result` for validation failures, so it supports both `?` and
`match`. It does **not** catch exceptions thrown while evaluating `getPerson()`.
If the local adapter can throw, catch and validate inside TypeScript and expose
a non-throwing, concretely typed function (for example returning `Person | null`).

## Importing npm packages

Import from npm packages the same way you would in TypeScript:

```tangi
import { useState, useEffect } from "react"
import { z } from "zod"
import { clsx } from "clsx"
```

Tangi checks direct named calls and namespace methods against TypeScript declarations. Overloads and generic results are resolved separately at each call. All imported calls use native JavaScript exception behavior. Use `Result.try` explicitly to catch a chosen operation.

Callbacks keep TypeScript's contextual parameter and return types during overload
selection and generic inference. Unused trailing callback context parameters do
not need to be representable in Tangi; parameters you declare still do. Argument
and callback mismatches point at the offending expression and retain TypeScript's
expected-type details.

Context also flows into callbacks nested in object arguments. For example, a
TypeScript SDK can declare:

```typescript
export function transform<T, U>(
  values: T[],
  options: { map: (value: T) => U },
): U[] {
  return values.map(options.map);
}
```

The Tangi caller does not need to annotate the callback parameter or its result:

```tangi
import { transform } from "@app/sdk"

export fn lengths(values: Array<string>) {
  transform(values, { map: (value) => value.length })
}
```

Here `value` is a string and `lengths` returns `Array<number>`. Accessing an
unknown callback field is a checking error, not an unchecked JavaScript access.

Explicitly annotated intermediate bindings participate in the same native
checks as direct calls. Generic results, conditional return types and mapped
records are evaluated from the installed TypeScript declarations, not approximated
by Tangi. String-literal discriminants remain precise when those records cross the
boundary, so subsequent overloads can select by their declared tag. An annotation
does not cast a foreign value: incompatible annotations and later calls still fail.

Standard libraries follow the effective tsconfig, including when `target` and
`lib` are omitted under `NodeNext`. Tangi uses installed TypeScript libraries when
they contain the native compiler's required default library; otherwise it uses
its bundled libraries. A launcher-only TypeScript installation does not hide
usable libraries in an ancestor package.

A direct call can also initialize a module binding, such as `export const width = stringWidth("Tangi")` after `import { stringWidth } from "bun"`. If a function returns `any` or `unknown`, validate the value in TypeScript before exporting it to Tangi. An import does not validate the return type.

## Fluent methods and schemas

Run `bun add zod` in the consuming package. The checker and language server read its installed declarations directly. No generated binding files are needed.

```tangi
import { z } from "zod"

const userSchema = z.object({ label: z.string().trim().min(2), age: z.number() })

export fn userLabel(label: string, age: number): string {
    const user = userSchema.parse({ label: label, age: age })

    user.label
}
```

Here `user.label` is a string. A wrong method argument such as `.min("two")` fails during checking. The schema can be a module binding or a local binding. Invalid input **throws** at runtime; importing the function does not make validation succeed.

For a nonthrowing check use `userSchema.safeParse({ label: label, age: age }).success`. If a builder depends on a shape Tangi cannot represent, keep that part in TypeScript and expose the data you need:

```ts
// sdk.ts
import { z } from "zod";
export function validCount(value: string) {
  return z.coerce.number().int().nonnegative().safeParse(value).success;
}
```

```tangi
import { validCount } from "./sdk"

export fn accepts(value: string): boolean { validCount(value) }
```

Here `safeParse` reports invalid input as data, so the adapter can return a boolean without throwing.

### Returning validation failures as Result

Schema builders are direct calls, not Results. Only wrap the operation whose
failure should become data:

```tangi
import { z } from "zod"

const schema = z.object({ name: z.string(), age: z.number().min(0) })

export fn validateUser(name: string, age: number) {
  Result.try(() => schema.parse({ name: name, age: age }), mapErr: Error.fromUnknown)
}
```

`safeParse` returns the library's own tagged data, not Tangi `Ok`/`Err`.
Argument expressions inside the thunk are caught too. Do not put `?` on a
builder or a direct parse call: neither returns a Tangi Result.

## A package that is not installed is an error

For direct calls checked by the native TypeScript engine:

| The package | Tangi reports | `tangi check` |
|---|---|---|
| is not in `node_modules` | **E013**, an error, and the fix to run | fails |
| is installed but its types cannot be resolved | TypeScript diagnostic at the import | fails |
| has matching declarations and arguments | nothing | passes |

The editor and the command line give the same answer, so a red line in your editor also fails continuous integration.

E013 names the command that fixes it:

```
error[E013]: cannot find module `"date-fns"`
  help: install the package: `bun add date-fns`. If it ships no type
        declarations, also add `bun add --dev @types/date-fns`
```

Install the matching `@types` package when declarations are missing. If the result is `any`, `unknown` or too complex to represent, validate it in a typed TypeScript wrapper. Tangi reports **E059** rather than accepting an unchecked result.

A TypeScript return type like `[string, ...number[]]` permits `["Bay"]`. A fixed pair would promise a second value that may be missing. Destructure the tuple in TypeScript with `const [name, ...values] = row()` and return `{ name, values }` instead. Tangi then checks `values[0]` as an `Option<number>`. A rest parameter on a function is different: callers can supply zero or more arguments after any required parameters.

Boundary checks honor `exactOptionalPropertyTypes` and
`noUncheckedIndexedAccess` from your tsconfig: an omitted optional field is
not the same as a present `undefined`, and unchecked array/dictionary reads
may be absent. Keep these options enabled in TypeScript consumers too.

Unsupported result types such as `unique symbol` are named in
the diagnostic. Expose a concrete supported value from a typed TypeScript
adapter instead of casting the result or changing import syntax. Overloaded
function values must be invoked before crossing the boundary; direct calls
still select their overload normally.

The opt-in interop regression corpus checks the same Tangi-generated declarations
with TypeScript 5.9.3, 6.0.3 and 7.1.1-rc. It exercises generics, nullable values,
discriminated unions and both strictness flags. Install its dependencies with
`cd experiments/tsrs-interop && bun install --frozen-lockfile`.
Run `bun run verify:packages` there after building the compiler, or set `TANGI`
to its absolute path. This focused corpus checks direct date-fns and Valibot
calls, Zustand and Effect adapters, runtime results, repeated-build declaration
stability and strict declaration consumers across all three TypeScript versions.
Unsupported nested record fields identify the field path in E059 diagnostics.
The qualification fixture also packs the generated package with `npm pack`
and checks an extracted, bare-package consumer with all three TypeScript
versions. It checks nested Kysely projections, partial mapped inputs, constrained
generic keys with inferred and partially explicit type arguments, Zod literal
overloads and nullable/optional schema results. Packing requires `npm` and `tar`;
no package installation or network access occurs during verification.
These checks use `strict`, `exactOptionalPropertyTypes` and
`noUncheckedIndexedAccess`; dependency declarations use `skipLibCheck`.
This is not a guarantee that every dependency's own declarations pass all three
compilers without `skipLibCheck`.

Two syntax boundaries matter when copying TypeScript examples:

- `{}` is a Tangi unit/block expression, not an empty JavaScript record. Passing
  it to a partial-record parameter can report **E001**. Expose a typed
  TypeScript factory returning the empty record, then call that factory from
  Tangi; nonempty records such as `{ name: "Ada" }` work directly.
- `null` is a literal and singleton type: write `T | null` for nullable data.
  `undefined` is not a Tangi expression or source type; use `None` for absence.

Some forms, including destructured bindings and JSX callbacks, still use the compatibility resolver. **W004** means that resolver could not check the call. A failed native query never retries through it.

### What Tangi never reports as a missing package

E013 names a package to install, so Tangi stays quiet whenever the specifier is not a package or something other than `node_modules` resolves it:

| Specifier | Why | What Tangi does |
|---|---|---|
| `node:fs`, `fs`, `fs/promises` | Node supplies the module, not its types | native checks need declarations; use `bun add --dev @types/node` and include `node` in `compilerOptions.types` |
| `#lib/helper` | `package.json` `imports` resolves it | nothing |
| `@app/lib/helper` | a tsconfig `paths` alias | nothing. Tangi reads the tsconfig next to your source file as well as the one at the project root |
| `src/lib/helper` | a tsconfig `baseUrl` path | nothing |
| anything, under Yarn Plug'n'Play | there is no `node_modules` to read | nothing |

A project that has simply not been installed yet still reports E013 on every npm import, because the package really is absent and `bun install` really is the fix.

## Explicit exception boundaries

All calls use native JavaScript behavior, including npm and relative TypeScript
imports. A sync throw escapes; a rejected promise stays rejected. There are no
trusted imports and no implicit Result wrappers. Argument checking still uses
installed TypeScript declarations. `?` propagates an existing Option or Result;
it does not catch exceptions or await promises.

Use a thunk to choose exactly what gets caught:

```tangi
import { parseYaml } from "yaml-lib"

fn decode(text: string) {
  Result.try(() => parseYaml(text), mapErr: Error.fromUnknown)
}
```

Without `mapErr`, `Result.try(() => operation())` returns `Result<T, unknown>`.
With `mapErr: Error.fromUnknown`, it returns `Result<T, Error>`. Only code executed
inside the thunk is caught, including argument expressions placed there. A throw
in the error mapper itself is not a successful recovery.

For a promise-returning thunk, the result is `Promise<Result<T, E>>`; invocation
throws and promise rejections become Err. Await before propagating:

```tangi
import { readFile } from "node:fs/promises"

export async fn loadText(path: string): Result<string, Error> {
  const text = Result.try(() => readFile(path, "utf8"), mapErr: Error.fromUnknown).await?
  Ok(text)
}
```

Do not start the operation before entering the thunk. `Result.try(() => pending)`
cannot catch a throw that already happened while creating `pending`.

Native `throw`, `try`/`catch`/`finally` are also available. A catch value is
`unknown`; normalize it before reading Error properties. A throw has type `never`.
`finally` runs for normal completion and abrupt exits; its value is not the
value of the try expression.

```tangi
fn fail(message: string): never { throw Error(message) }

fn message(): string {
  try { fail("missing") } catch (cause) { Error.fromUnknown(cause).message }
}
```

`Option.orThrow(option, () => Error("missing"))` calls its factory only for None.
`Result.orThrow(result)` throws the original Err value;
`Result.orThrow(result, (cause) => Error.fromUnknown(cause))` maps only Err.
`Some(null)` is present and must not invoke an Option fallback. Normalization
with `Error.fromUnknown` preserves an existing Error's identity; thrown values
need not already be Errors.

## Bridging TypeScript types

Use `type` to name an existing structural type. Two utilities bridge TypeScript operators:

- `A | B | ...` compiles to `A | B | ...`
- `Intersect<A, B, ...>` compiles to `A & B & ...`

Plain aliases and TS utility types (`Partial`, `Pick`, `ReturnType`, ...) work directly on the RHS.

A `{ [key: string]: number }` with no other members supports
`Record.get(scores, key)`, including when the index is readonly. Handle a
missing key even for a numeric value. For numeric or mixed indexes, export a typed lookup.
Read readonly arrays and tuples directly; copy with `Array.from` in TypeScript
before exposing a mutable array. A mutable annotation is not a conversion.

When a function takes an intersection of records, pass the required fields
from both. For a grouped `(A | B) & Flags` input, keep the alias and factory
in TypeScript. Likewise narrow a foreign `kind` discriminator inside a typed
TypeScript function and pass the result to Tangi. Use native `match` for Tangi
variants. Rebuild and check a separate caller against the shipped declarations
with `strict`, `exactOptionalPropertyTypes` and `noUncheckedIndexedAccess`.

### String-literal unions

Many TypeScript libraries use string literal unions for configuration and options:

```typescript
// React
type HTMLInputTypeAttribute = "text" | "password" | "email" | "number";

// API clients
type Method = "GET" | "POST" | "PUT" | "DELETE";
```

In Tangi, write the union directly:

```tangi
type HttpMethod = "GET" | "POST" | "PUT" | "DELETE"

fn describe(method: HttpMethod): string {
    match method {
        "GET" -> "fetching",
        "POST" -> "creating",
        "PUT" -> "updating",
        "DELETE" -> "removing",
    }
}
```

The match is exhaustive -- if you miss a variant, the compiler tells you. The type compiles directly to a TypeScript string union (no tags, no wrapping).

Use `type M = "a" | "b"` for string values and `enum` for tagged constructors.

### Type aliases

Alias TypeScript types with plain `=`:

```tangi
import { ComponentProps } from "react"

type DivProps = ComponentProps<"div">
type PartialUser = Partial<User>
type UserKeys = Pick<User, "name" | "email">
```

Record utilities retain known imported field types through generic aliases:

```tangi
import { Customer } from "./crm"
type Public = Pick<Customer, "name">
type Patch<T> = Partial<Omit<T, "id">>
export fn display(customer: Public): string { customer.name }
export fn update(customer: Patch<Customer>): Option<string> { customer.name }
```

For known record shapes, `Pick` rejects keys absent from the source; `Omit`
allows absent keys, as TypeScript does. `Partial` makes fields optional and
`Readonly` preserves readable field types. Because imported boundary types do not
distinguish nullable payloads from optional properties, Tangi conservatively retains
`Option` fields under `Required`; it never assumes a required nullable field is present.
`Partial` preserves existing `Option` and `Settable` fields, including nullable
optional properties; it does not nest absence wrappers.
`Pick<T, ...>` with an unconstrained generic source is rejected: apply `Pick` to a
concrete imported record instead. Both `Pick` and `Omit` reject unconstrained
generic keys, including parameters nested inside `OneOf`; supply concrete literal
keys instead. Literal `OneOf` keys are checked individually.
Opaque declarations still require TypeScript to evaluate their utilities.

### Intersections

Combine TypeScript types with `Intersect<>`:

```tangi
import { tv, VariantProps } from "tailwind-variants"

const cardVariants = tv({ base: "rounded-xl", variants: { size: { sm: "p-2" } } })
type CardProps = Intersect<VariantProps<typeof cardVariants>, { className: string }>
```

For Tangi-native record composition, prefer `...Spread` in a `{ }` record body:

```tangi
struct CardProps {
  ...VariantProps<typeof cardVariants>,
  className: string,
}
```

### Function-type aliases

Use `->` for function types. Parameter labels are optional documentation:

```tangi
import { Request, Response } from "express"

type Handler = (req: Request, res: Response) -> Promise<()>
```

## Nullable and optional type conversion

Only `undefined` denotes `None`. Nullable data is written `T | null`; `null`
is a present value, not an alternative spelling of absence.

| TypeScript type | Tangi type |
|----------------|-----------|
| `T \| null` | `T \| null` |
| `T \| undefined` | `Option<T>` |
| `T \| null \| undefined` | `Option<T \| null>` |
| `x?: T` (function param) | `x: Option<T> = None` |
| `x?: T \| null` | `x: Option<T \| null> = None` |
| `x: T \| null \| undefined` | `Option<T \| null>` (required key) |
| `any` | `unknown` |

These conversions apply inside promises, callback results, arrays and tuples.
They do not infer patch intent: use `Mutation<T>` for sparse updates.

```tangi
import { getElementById } from "some-dom-lib"
// .d.ts: getElementById(id: string): Element | null
match getElementById("app") {
  null -> Console.error("element not found"),
  el -> render(el),
}
```

An exported `Option<string>` has TypeScript type `string | undefined`;
`Option<string | null>` also admits null. `Some(null)` is present and
`Option.map` invokes its callback with null. `Some` erases to its payload;
`Some(None)` and other undefined-capable payloads are rejected because their
states would collide. Wrap such a payload in a record or tagged union.

Use `Option.fromNullable(value)` to deliberately collapse null to `None`, and
`Option.toNullable(option)` to send `None` as null to a null-only destination.
Neither operation can recover a distinction already lost.

Optional object properties follow the same rule: `label?: string | null`
reads as `Option<string | null>`. A missing property reads as `None`; an
explicit null remains present. On output, `None` omits an optional key while
null writes the key with null. An Option record field is optional in Tangi; a nullable field is still required. These rules preserve `exactOptionalPropertyTypes`; a read
alone does not tell you whether an undefined-valued key exists. Use membership
when key presence matters.

Omitting a trailing optional argument differs from skipping a middle position:
the latter needs an undefined placeholder to keep later arguments in position.
An explicit null is a supplied argument. Check `arguments.length` as well as
values when migrating APIs that observe argument count.

For patch contracts, use `Mutation<T>`. Omit a key to preserve its value;
an own None clears an optional field. Null assigns a nullable field. Use the
mutation codec, not plain JSON, when serializing explicit clears.

A required nullable read now preserves null without an adapter. Zod's
`.nullable()` accepts null, not undefined; when deliberately converting an
Option to that contract, use the generated helper:

```ts
import { toNullable } from "@acme/users/helpers";
import { nullableName } from "@acme/users";
import { z } from "zod";

const value = nullableName();
const checked = z.object({ name: z.string().nullable() }).parse({
  name: toNullable(value.name),
});
```

`toNullable` converts a value, not an entire record recursively. Do not apply it
to `Settable` values, where omission and clearing are distinct operations.

### Consuming tagged unions from TypeScript

Generated unions use a `__tag` string discriminant. TypeScript callers can switch
on it directly; no runtime package is needed. Opt in with `tangi config helpers`
to expose generated helpers from your package's `/helpers` subpath:

```ts
import { isTag, assertNever, type Variant } from "@acme/users/helpers";
import type { Reply } from "./generated/replies.js";

type ReadyReply = Variant<Reply, "Ready">;
function label(reply: Reply): string {
  if (isTag(reply, "Ready")) return reply.value;
  switch (reply.__tag) {
    case "Missing": return "missing";
    default: return assertNever(reply);
  }
}
```

Here `Reply` is a generated union with `Ready(string)` and `Missing` variants.
`isTag` narrows a literal tag without copying the original value. Dynamic
union-valued tags return a boolean without narrowing away possible variants.
`Variant` selects a payload type, and `assertNever` makes an unhandled variant
a compile error. Keep `strict` and `exactOptionalPropertyTypes` enabled in
declaration consumers.

## Using React hooks

React hooks work directly:

```tangi
import { useState, useEffect, useCallback } from "react"

export fn Counter(): JSX.Element {
  const (count, setCount) = useState(0)

  useEffect(() => {
    Console.log("count changed:", count)
  }, [count])

  <button onClick={() => setCount(count + 1)}>
    {`Count: ${count}`}
  </button>
}
```

## Using React component libraries

Third-party React components work as regular JSX:

```tangi
import { Button, Dialog } from "@radix-ui/react"

export fn MyPage(): JSX.Element {
  const (open, setOpen) = useState(false)

  <div>
    <Button onClick={() => setOpen(true)}>Open</Button>
    <Dialog open={open} onOpenChange={setOpen}>
      <p>Dialog content</p>
    </Dialog>
  </div>
}
```

For imported components with directly representable attributes and children, Tangi checks React 19’s `ref` prop and children against the component’s TypeScript declaration. Errors point to the Tangi attribute or child. Spreads and expressions that require local bindings can still use the compatibility checker. Keep a strict TypeScript consumer for your published API.

Use `(event) => event.preventDefault()` for common event operations. For element-specific access, export a typed handler from TSX (for example `MouseEventHandler<HTMLButtonElement>`) and pass it as `onClick={onButtonClick}`. Tangi’s intrinsic `Event` does not model React’s element-specific `currentTarget`.

## Globals (browser and runtime APIs)

Use `tangi.jsonc` or `tangi.config.tg` to select the APIs available to your package:

```jsonc
{
  // Comments and trailing commas are allowed.
  "runtime": "browser",
}
```

```tangi
const url = window.location.href
navigator.clipboard.writeText("hello") |> await
const width = window.innerWidth
```

Profiles are `es`, `browser`, `node`, `bun` and `worker`. For example, `"runtime": "node"` selects Node rather than browser globals. Install the declarations required by your runtime.

Configured globals come only from the profile plus explicitly listed `types` packages or local `.d.ts` files. `tsconfig.json` settings, other installed type packages and global augmentations in imported modules do not expand that allowlist. Imports still expose their ordinary module exports.

For multi-target packages, named environments select files by suffix or include patterns; unmatched files are shared, not granted the union of every target's globals.

Without a Tangi config, existing `tsconfig.json` `lib`/`types` behavior remains unchanged. See [Configuration](/docs/reference/configuration/#runtime-environments) for profiles, explicit declarations, file selection and inheritance.

## Output

Tangi's compiled output is standard TypeScript. Your build tool (Vite, Next.js, etc.) processes it like any other `.ts` file. There is no Tangi-specific runtime or framework to install.
