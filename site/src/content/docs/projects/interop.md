---
title: TypeScript and npm
---

## Consume a Tangi module

The [first example](/start/) uses the package-private import `#tangi/ice`. Node and Bun resolve it at runtime, and TypeScript finds declarations with `NodeNext`, `Node16` or `bundler` resolution. With a bundler that handles `.tg`, import the source instead. Preview the changes with `tangi add vite --dry-run`, then run `tangi add vite` and review the generated files. The command doesn't install dependencies.

For TypeScript consumers beside `src/ice.tg`, merge these options into `tsconfig.json`:

```json
{
  "compilerOptions": {
    "module": "ESNext",
    "moduleResolution": "bundler",
    "allowArbitraryExtensions": true,
    "rootDirs": ["./src", "./.tangi/src"]
  }
}
```

Run `tangi build src/` before checking the TypeScript consumer. An explicit `./ice.tg` import lets TypeScript find the generated `.d.tg.ts`. `rootDirs` only affects resolution during type checking; it doesn't teach Node to load `.tg` files.

## Capture failure at the boundary

Install a dependency in the consuming package so Tangi can read its TypeScript declarations. At SDK call sites, Tangi checks imported record shapes and defaulted arguments. A callback accepting `...values: number[]` gives each positional input the type `number`. All JavaScript calls, including npm calls and React hooks, are native calls: they return the declared value and can throw. There is no import trust modifier.

Use `Result.try(() => operation(), mapErr: Error.fromUnknown)` where your caller needs a normalized `Error` failure value. Without a mapper, failure has type `unknown` and preserves the thrown payload; another mapper can choose a public string or domain error. A promise-returning operation produces `Promise<Result<T, E>>`; `.await?` waits and propagates the captured error in a compatible Result function. Ordinary `await` does not capture rejection. The [boundary tutorial](/tutorials/boundaries/) combines strict parsing, synchronous exceptions and asynchronous rejection.

## What crosses directly?

Start with the declaration your dependency ships. If you only need a product's SKU and stock, [use the imported row directly](#use-imported-rows-in-a-generic-lookup). That way a change in the SDK reaches the code that reads the field.

Sometimes you need to make a decision that only the SDK understands. Keep that decision in a small TypeScript function and give Tangi the result. For instance, a delivery service might return either a tracking number or a failure code. You want a label for the screen, without copying every possible response into your app.

For example, if the SDK exports `Row` as `{ kind: "ready"; value: string } | { kind: "failed"; error: number }`, TypeScript can check both branches in one place:

```ts
import type { Row } from "./sdk";

export function label(row: Row): string {
  return row.kind === "ready" ? row.value : `error:${row.error}`;
}
```

Import `label` in Tangi and pass it the SDK result. No cast or copy of `Row` is needed. This adapter assumes a typed SDK value; validate untrusted JSON first.

For an open intersection such as `{ label: string } & { [key: string]: string }`, an aliased call in Tangi can miss an invalid label or extra value. Keep construction in TypeScript so it checks both constraints:

```ts
export function submitLabel(label: string, extra: string) {
  return submit({ label, extra });
}
```

Before switching implementations, run the same consumer against the original package, the packed replacement and the restored original. Check declarations with `strict`, `exactOptionalPropertyTypes` and `noUncheckedIndexedAccess`, then execute the built JavaScript. An exact ESM export takes precedence over a wildcard; a `null` exclusion beats a broader wildcard even if the private file was packed.

Helpers are opt-in. [Enable the helper export](#consume-tagged-results) with `tangi config helpers` and rebuild. Import from the package subpath, for example `@acme/users/helpers`, not the package root.

## Check a request before sending it

Suppose a client accepts two HTTP methods and requires a content type. Keep that contract in the TypeScript module that owns the client. This local example constructs a native `Request` without sending any traffic. Save this as `src/boundary.ts`. The next examples share this file.

```ts title="boundary.ts"
export const states = new Map<string, string>([["WA", "Washington"]]);
export interface Product {
  sku: string;
  stock: number;
}
export interface RequestOptions {
  method: "GET" | "POST";
  headers: { "Content-Type": string };
  retries: number[];
}
export function prepare(options: RequestOptions): string {
  const request = new Request("https://example.org/orders", options);
  return [request.method, request.headers.get("Content-Type"), options.retries.length].join(" ");
}
```

```tangi title="request.tg"
import { prepare } from "./boundary"

export fn orderRequest(): string {
    prepare({ method: "POST", headers: { "Content-Type": "application/json" }, retries: [] })
}
```

```ts title="request.ts"
import { prepare } from "./src/boundary";
export function orderRequest() {
  return prepare({ method: "POST", headers: { "Content-Type": "application/json" }, retries: [] });
}
```

```ts title="main.ts"
import { orderRequest } from "#tangi/request";
console.log(orderRequest());
```

```text
POST application/json 0
```

Quote the header because its hyphen is part of the wire name. The imported parameter supplies the type of the empty retry list. Try `"DELETE"`, a numeric header or `["later"]`: each violates a different part of the contract. The call is native, so exceptions escape. Here the URL and options are fixed; use an explicit `Result.try` around it when callers need to handle a construction failure as data.

## Read a TypeScript Map

Use the `states` map from `src/boundary.ts` above without rebuilding it from entries. The TypeScript equivalent lives at the project root.

```tangi title="lookup.tg"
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
import { label } from "#tangi/lookup";
console.log(label("WA"), label("XX"));
```

```text
Washington unknown
```

A missing key returns `None`. An empty label stays empty. The compiler can use `??` for the literal fallback in `label`. A fallback function call still runs eagerly; use `Option.unwrapOrElse` if it should run only on a miss.

Use a TypeScript adapter for `ReadonlyMap`, objects with similar methods, or maps where `null` and `undefined` are distinct keys. `Record.get` and `Record.has` inspect only own keys of a plain object. An inherited `toString` is missing, while a key explicitly set to zero is present.

## Use imported rows in a generic lookup

An index can support different key types without redefining the product in Tangi. Import the original type, put the lookup on a generic struct and give callers a simple function. The missing case stays visible in the generated declaration.

```tangi title="inventory.tg"
import { Product } from "./boundary"

struct Inventory<K> { entries: Map<K, Product> }
impl Inventory<K> {
    fn lookup(self, key: K): Option<Product> {
        self.entries |> Map.get(key)
    }
}

export fn stock(items: Array<Product>, sku: string): Option<number> {
    const inventory: Inventory<string> = Inventory {
        entries: items |> Array.indexBy((item) => item.sku),
    }
    inventory.lookup(sku).map((item) => item.stock)
}
```

```ts title="inventory.ts"
import type { Product } from "./src/boundary";
class Inventory<K> {
  constructor(private entries: Map<K, Product>) {}
  lookup(key: K) {
    return this.entries.get(key);
  }
}
export function stock(items: Product[], sku: string) {
  const inventory = new Inventory(new Map(items.map((item) => [item.sku, item] as const)));
  return inventory.lookup(sku)?.stock;
}
```

```ts title="main.ts"
import { stock } from "#tangi/inventory";
const rows = [{ sku: "tea", stock: 0, aisle: 4 }];
console.log(stock(rows, "tea"), stock(rows, "rice") ?? "unknown");
```

```text
0 unknown
```

The caller's row has an extra field, `aisle`. Its required fields still fit `Product`. Changing `stock` to text would break that contract. For repeated lookups, build the index outside the loop and reuse it.

## Keep absence and null separate

A warehouse can omit a note, explicitly clear it with null or supply text. These are three different instructions. Preserve them across the boundary rather than defaulting both missing values with `??`.

```tangi title="note.tg"
export fn action(note: Option<string | null>): string {
    match note {
        None -> "keep",
        Some(value) -> if value == null { "clear" } else { "replace" },
    }
}
```

```ts title="note.ts"
export function action(note: string | null | undefined) {
  if (note === undefined) return "keep";
  return note === null ? "clear" : "replace";
}
```

```ts title="main.ts"
import { action } from "#tangi/note";
console.log(action(undefined), action(null), action(""));
```

```text
keep clear replace
```

Even an empty string is a replacement. For an imported `note?: string | null`, pass the field directly. For a fixed `readonly [string, number]`, read each position at its declared type. If the SDK instead uses an optional or rest tuple element, expose a named record in TypeScript so the missing position is explicit. Do the same for an unsupported union rather than casting away a failing case.

## Omit an argument or send null

A required TypeScript `value: T | null` stays `T | null`; `value: T | undefined` becomes `Option<T>` and `value: T | null | undefined` becomes `Option<T | null>`. A required key must exist even when its value is undefined. These rules also apply inside promises, callback results and collection elements.

An optional `discount?: number | null` reads as `Option<number | null>`. Omit a trailing argument for omission, pass null explicitly for null, or pass `Some(0)` for zero. Skipping a middle argument needs an undefined placeholder to preserve later positions. Check argument count when the API observes it. Conversion must not duplicate getters or reorder effects.

Nullable reads are not patches. For a derived record, use `Mutation<T>` to express sparse updates: omitted keys preserve the saved value, an own `None` clears an optional field, and null is an assignment only for a nullable field. Use the mutation codec rather than plain JSON serialization to preserve clear intent.

## Ship a relative CommonJS loader

Suppose `src/index.tg` imports `../native/index.cjs`, with `native/index.d.cts` beside it. Include both directories in the deployment root:

```sh
tangi build src/ --dependencies emit --root-dir . --emit js --out-dir dist
```

The generated ESM in `dist/src/` loads the CommonJS file in `dist/native/`. Tangi copies the loader, its declaration and its explicit relative `.cjs` dependencies. Your native build still supplies `.node` binaries and dynamically selected assets. Stage them where the loader expects them, or install the add-on as a separate package.

## Validate external data

Tangi uses the TypeScript signatures of Zod, ArkType and Valibot to infer the data returned by a successful parse. A throwing method such as Zod’s `parse` still throws. Capture it explicitly with `Result.try(() => schema.parse(input), mapErr: (error) => Error.fromUnknown(error))`. Use `?` inside a compatible Result function to propagate failure, or match the result to show a form error. A TypeScript annotation alone does not validate JSON.

## Consume tagged results

For a library emitting JavaScript, run `tangi config helpers` and rebuild. Import `Variant` as a type and `assertNever` as a value from the package’s `/helpers` entry, not its root. For example, `Variant<Reply, "Ready">` selects the ready case from a tagged union. In TypeScript, use `return assertNever(reply)` in the default branch of a switch on `reply.__tag`. Adding a new case to the union then points TypeScript at the missing branch.

## Returning null to TypeScript

Tangi represents `None` as undefined; `Option<string>` does not admit null. `Option<string | null>` can carry present null. If the next API accepts only `string | null`, use `Option.toNullable` in Tangi or the generated `toNullable` helper in TypeScript. With helpers enabled, you can pass it directly to `map`:

```ts
import { toNullable } from "@acme/users/helpers";

const names: (string | null)[] = nicknames.map(toNullable);
```

For a single value without helpers, `user.nickname ?? null` does the same job. Both forms preserve empty strings. Avoid this conversion for sparse mutations: an omitted update and a request to clear a field mean different things.

## React projects

Start with a TypeScript component that owns events, hooks and rendering. Import a Tangi function to decide what an action does. The [checkout tutorial](/tutorials/checkout/) shows how to keep state transitions independent of the UI framework.

Preview `tangi init --template react --dry-run dashboard` for a React starter. The React and TanStack starters keep the publishing workflow in Tangi and render it in TSX. In a component, destructure hook results as a tuple: `const (count, setCount) = useState(0)`. Keep browser-only APIs in a [browser environment](/reference/config/).
