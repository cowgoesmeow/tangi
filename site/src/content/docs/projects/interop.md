---
title: TypeScript and npm
---

## Consume a Floe module

The [first example](/start/) uses the package-private import `#floe/ice`. Node and Bun resolve it at runtime, and TypeScript finds declarations with `NodeNext`, `Node16` or `bundler` resolution. With a bundler that handles `.fl`, import the source instead. Preview the changes with `floe add vite --dry-run`, then run `floe add vite` and review the generated files. The command doesn't install dependencies.

For TypeScript consumers beside `src/ice.fl`, merge these options into `tsconfig.json`:

```json
{
  "compilerOptions": {
    "module": "ESNext",
    "moduleResolution": "bundler",
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.floe/src"]
  }
}
```

Run `floe build src/` before checking the TypeScript consumer. An explicit `./ice.fl` import lets TypeScript find the generated `.d.fl.ts`. `rootDirs` only affects resolution during type checking; it doesn't teach Node to load `.fl` files.

## Trust at the boundary

Install a dependency in the consuming package so Floe can read its TypeScript declarations. At SDK call sites, Floe checks imported record shapes and defaulted arguments. A callback accepting `...values: number[]` gives each positional input the type `number`. By default an npm function call is wrapped in a `Result` to represent exceptions. Handle it with [pattern matching](/language/errors/).

An explicit `import trusted { useState } from "react"` calls the hook directly. Exceptions then escape. Reserve this for APIs where the caller accepts that contract. A local TypeScript adapter can catch an exception and return a typed error instead.

## What crosses directly?

Start with the declaration your dependency ships. **Direct** means you can call or forward that shape in Floe. An **adapter** is a small TypeScript function that performs the operation Floe can't express. Keep the original SDK types there instead of maintaining a second declaration.

| What you need                                                                           | Support                         | How to use it                                                                                                                                                                                                 |
| --------------------------------------------------------------------------------------- | ------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Generic defaults, constraints and overloads                                             | Direct                          | Pass concrete arguments. Callback results flow through pipes and promises. Omit a trailing optional argument or supply `Some(value)` when its parameter is an `Option`. Rest arguments are individual values. |
| Missing fields and updates                                                              | Direct                          | Read an optional field as `Option`. Use `Settable` when clearing a field with `null` differs from leaving it unchanged.                                                                                       |
| Readonly arrays and fixed tuples                                                        | Direct for reads                | Let the return type infer. A mutable annotation doesn't copy a value and may pass Floe but fail strict TypeScript. For a mutable array, return `Array.from(values)` in a TS adapter.                          |
| `{ [key: string]: number }`, including `readonly`                                       | Direct for reads                | `Record.get(scores, key)` returns an `Option<number>`. A missing key is absent; a stored zero is present.                                                                                                     |
| Numeric or mixed field/index signatures                                                 | Unsupported as a plain `Record` | Expose a typed lookup in TypeScript. Check own keys if inherited keys must count as missing.                                                                                                                  |
| Concrete literal arms, `Pick`, `Partial` and mapped records                             | Direct for known fields         | Forward the typed record. For native Floe unions, use `match` to narrow each branch.                                                                                                                          |
| Narrowing a foreign union with `if row.kind == "ready"`                                 | Adapter                         | Floe doesn't implement TypeScript's flow analysis for arbitrary discriminants. Narrow in TypeScript as below.                                                                                                 |
| Recursive records, re-exported aliases, closed record intersections and generic results | Direct                          | Package the declaration and its dependencies. Satisfy **both** sides of an intersection.                                                                                                                      |
| Branded IDs and grouped types like `(A \| B) & Flags`                                   | Adapter for construction        | Use an SDK validator or factory. Forward its result rather than passing a plain string or rebuilding the union from a literal. Parenthesized TS type expressions aren't Floe syntax.                          |
| Schema methods and callbacks                                                            | Direct for checked signatures   | Zod `parse`, `safeParse` and `transform` and TanStack Query `select` infer the tested payloads. React's event context belongs to the element; keep JSX tooling in your framework.                             |
| Query builders and HTTP lifecycles                                                      | Adapter                         | Keep Kysely or Drizzle query construction and Hono handler setup in TypeScript. Pass typed inputs and return the selected data, not the builder.                                                              |

For example, if the SDK exports `Row` as `{ kind: "ready"; value: string } | { kind: "failed"; error: number }`, TypeScript can check both branches in one place:

```ts
import type { Row } from "./sdk";

export function label(row: Row): string {
  return row.kind === "ready" ? row.value : `error:${row.error}`;
}
```

Import `label` in Floe and pass it the SDK result. No cast or copy of `Row` is needed. This adapter assumes a typed SDK value; validate untrusted JSON first.

For an open intersection such as `{ label: string } & { [key: string]: string }`, an aliased call in Floe can miss an invalid label or extra value. Keep construction in TypeScript so it checks both constraints:

```ts
export function submitLabel(label: string, extra: string) {
  return submit({ label, extra });
}
```

Before switching implementations, run the same consumer against the original package, the packed replacement and the restored original. Check declarations with `strict`, `exactOptionalPropertyTypes` and `noUncheckedIndexedAccess`, then execute the built JavaScript. An exact ESM export takes precedence over a wildcard; a `null` exclusion beats a broader wildcard even if the private file was packed.

Helpers are opt-in. [Enable the helper export](#consume-tagged-results) with `floe config helpers` and rebuild. Import from the package subpath, for example `@acme/users/helpers`, not the package root.

## Read a TypeScript Map

Keep the lookup table in TypeScript. For example, `src/boundary.ts` can export a standard `Map`:

```ts title="boundary.ts"
export const states = new Map<string, string>([["WA", "Washington"]]);
```

In `src/lookup.fl`, use the existing map without rebuilding it from entries. The TypeScript equivalent below lives at the project root.

```floe title="lookup.fl"
import { states } from "./boundary"

export fn stateName(code: string): Option<string> {
    Map.get(states, code)
}

export fn label(code: string): string {
    Option.unwrapOr(Map.get(states, code), "unknown")
}
```

```ts title="lookup.ts"
import { states } from "./src/boundary";

export function stateName(code: string): string | undefined {
  return states.get(code);
}

export function label(code: string): string {
  return states.get(code) ?? "unknown";
}
```

```ts title="main.ts"
import { label } from "#floe/lookup";
console.log(label("WA"), label("XX"));
```

```text
Washington unknown
```

A missing key returns `None`. An empty label stays empty. The compiler can use `??` for the literal fallback in `label`. A fallback function call still runs eagerly; use `Option.unwrapOrElse` if it should run only on a miss.

Use a TypeScript adapter for `ReadonlyMap`, objects with similar methods, or maps where `null` and `undefined` are distinct keys. `Record.get` and `Record.has` inspect only own keys of a plain object. An inherited `toString` is missing, while a key explicitly set to zero is present.

## Omit an argument or send null

A required TypeScript `value: T | null` stays `T | null`; `value: T | undefined` becomes `Option<T>` and `value: T | null | undefined` becomes `Option<T | null>`. A required key must exist even when its value is undefined. These rules also apply inside promises, callback results and collection elements.

An optional `discount?: number | null` reads as `Option<number | null>`. Omit a trailing argument for omission, pass null explicitly for null, or pass `Some(0)` for zero. Skipping a middle argument needs an undefined placeholder to preserve later positions. Check argument count when the API observes it. Conversion must not duplicate getters or reorder effects.

Nullable reads are not patches. Choose `Settable<number>` explicitly when `Unchanged`, `Clear` and `Value(0)` describe update intent. `Clear` sends null; `Unchanged` omits a defaulted field or trailing argument, but keeps a required key with undefined. Null- or undefined-capable `Value` payloads are rejected because they collide with control states.

## Ship a relative CommonJS loader

Suppose `src/index.fl` imports `../native/index.cjs`, with `native/index.d.cts` beside it. Include both directories in the deployment root:

```sh
floe build src/ --root-dir . --emit js --out-dir dist
```

The generated ESM in `dist/src/` loads the CommonJS file in `dist/native/`. Floe copies the loader, its declaration and its explicit relative `.cjs` dependencies. Your native build still supplies `.node` binaries and dynamically selected assets. Stage them where the loader expects them, or install the add-on as a separate package.

## Validate external data

Floe uses the TypeScript signatures of Zod, ArkType and Valibot to infer the data returned by a successful parse. Keep throwing operations such as Zod’s `parse` untrusted. Use `?` inside a function returning `Result` to propagate a validation failure, or match the result to show a form error. A TypeScript annotation alone does not validate JSON.

## Consume tagged results

For a library emitting JavaScript, run `floe config helpers` and rebuild. Import `Variant` as a type and `assertNever` as a value from the package’s `/helpers` entry, not its root. For example, `Variant<Reply, "Ready">` selects the ready case from a tagged union. In TypeScript, use `return assertNever(reply)` in the default branch of a switch on `reply.__tag`. Adding a new case to the union then points TypeScript at the missing branch.

## Returning null to TypeScript

Floe represents `None` as undefined; `Option<string>` does not admit null. `Option<string | null>` can carry present null. If the next API accepts only `string | null`, use `Option.toNullable` in Floe or the generated `toNullable` helper in TypeScript. With helpers enabled, you can pass it directly to `map`:

```ts
import { toNullable } from "@acme/users/helpers";

const names: (string | null)[] = nicknames.map(toNullable);
```

For a single value without helpers, `user.nickname ?? null` does the same job. Both forms preserve empty strings. Avoid this conversion for `Settable`: an omitted update and a request to clear a field mean different things.

## React projects

Start with a TypeScript component that owns events, hooks and rendering. Import a Floe function to decide what an action does. The [checkout tutorial](/tutorials/checkout/) shows how to keep state transitions independent of the UI framework.

Preview `floe init --template react --dry-run dashboard` for a React starter. The React and TanStack starters keep the publishing workflow in Floe and render it in TSX. In a component, destructure hook results as a tuple: `const (count, setCount) = useState(0)`. Keep browser-only APIs in a [browser environment](/reference/config/).
