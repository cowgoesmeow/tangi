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

Install a dependency in the consuming package so Floe can read its TypeScript declarations. By default an npm function call is wrapped in a `Result` to represent exceptions. Handle it with [pattern matching](/language/errors/).

An explicit `import trusted { useState } from "react"` calls the hook directly. Exceptions then escape. Reserve this for APIs where the caller accepts that contract. A local TypeScript adapter can catch an exception and return a typed error instead.

## Validate external data

Floe uses the TypeScript signatures of Zod, ArkType and Valibot to infer the data returned by a successful parse. Keep throwing operations such as Zod’s `parse` untrusted. Use `?` inside a function returning `Result` to propagate a validation failure, or match the result to show a form error. A TypeScript annotation alone does not validate JSON.

## Consume tagged results

For a library emitting JavaScript, run `floe config helpers` and rebuild. Import `Variant` as a type and `assertNever` as a value from the package’s `/helpers` entry, not its root. For example, `Variant<Reply, "Ready">` selects the ready case from a tagged union. In TypeScript, use `return assertNever(reply)` in the default branch of a switch on `reply.__tag`. Adding a new case to the union then points TypeScript at the missing branch.

## Returning null to TypeScript

Floe represents `None` as `undefined`, and an `Option<string>` can also carry `null` from TypeScript. If the next API accepts only `string | null`, convert at that boundary. With helpers enabled, you can pass `toNullable` directly to `map`:

```ts
import { toNullable } from "@acme/users/helpers";

const names: (string | null)[] = nicknames.map(toNullable);
```

For a single value without helpers, `user.nickname ?? null` does the same job. Both forms preserve empty strings. Avoid this conversion for `Settable`: an omitted update and a request to clear a field mean different things.

## React projects

Start with a TypeScript component that owns events, hooks and rendering. Import a Floe function to decide what an action does. The [checkout tutorial](/tutorials/checkout/) shows how to keep state transitions independent of the UI framework.

Preview `floe init --template react --dry-run dashboard` for a React starter. The React and TanStack starters keep the publishing workflow in Floe and render it in TSX. In a component, destructure hook results as a tuple: `const (count, setCount) = useState(0)`. Keep browser-only APIs in a [browser environment](/reference/config/).
