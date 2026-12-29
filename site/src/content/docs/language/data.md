---
title: Records and variants
---

Use records for fields that belong together, tuples for small positional groups, and variants for mutually exclusive states.

Nullable data uses `T | null`, where null is a singleton value, not absence.
For example, `string | null` accepts text or null; `Option<string | null>` also
accepts `None`. `Some(null)` is present. Use [explicit conversions](/language/errors/)
when an external API intentionally treats null as missing.

Tangi separates structural aliases from nominal data:

- `type Name = RHS` names an existing **structural** type: record shapes, function types, generic applications, intersections, `typeof`, nullable types and `OneOf<"a", "b">` string unions.
- `struct Name<T> { field: T }` declares a **nominal record**, constructed with `Name { field: value }`. There is no `=`.
- `enum Name<T> { A, B(T), C { value: T }, }` declares **nominal variants**, separated by commas. A single-variant wrapper is `enum Id { Id(string), }`.
- `opaque type Name = string` brands a structural representation; `opaque struct` and `opaque enum` hide nominal fields and constructors outside the defining module.

**Upgrading from 0.35:** old `type` records and tagged sums must become `struct` and `enum`, not structural aliases. Rename old `typealias` to `type`, and inherent `for Foo` blocks to `impl Foo`. Keep `impl Trait for Foo` and extension imports (`import { for Foo }`). Remove per-method `export` in trait implementations: visibility comes from the trait. The migrator handles redundant modifiers and unambiguous calls to local nominal methods; review imported calls separately. There are no legacy syntax aliases.

Preview the explicit one-time source migration with `tangi migrate --from-035 --dry-run <path>`, then run `tangi migrate --from-035 <path>`. Review the changes before formatting. Run this once, only on original 0.35 `.tg` files: `type A = { ... }` is valid in both versions and the migration treats it as an old nominal record.

After migration, run `tangi check`. The syntax migration does not guess which struct owns a bare call. Rewrite `display(user)` as `user.display()` or `User.display(user)` if it was a struct method. If an ordinary function shares the name, `user |> display` uses that function; qualify the method to disambiguate.

Aliases must expand to a finite type. For recursive records, use a nominal definition such as `struct Tree { children: Array<Tree> }`.

## Inherent methods: dot and pipe

Group methods with `impl`, including generic and primitive receivers. `self` is explicit and first; its type comes from the receiver:

```tangi title="methods.tg"
struct User { name: string }
impl User {
    fn display(self): string { self.name }
}
const user = User { name: "Ada" }
const dotted = user.display()
const piped = user |> display

impl Array<User> {
    fn names(self): Array<string> { self |> map(.name) }
}
impl string {
    fn excited(self): string { `${self}!` }
}
```

```ts title="methods.ts"
type User = { name: string };
function display(user: User): string {
  return user.name;
}
const user: User = { name: "Ada" };
const dotted = display(user);
const piped = display(user);

function names(users: User[]): string[] {
  return users.map((user) => user.name);
}
function excited(value: string): string {
  return `${value}!`;
}
```

On a struct, `user.display()`, `User.display(user)` and `user |> display` select the same method. The receiver is evaluated once. A method doesn't define a free function: `display(user)` needs its own declaration. A callable field wins on dot calls. Use pipes for trait methods and extensions on primitives and collections.

## Generic structs and associated functions

An `impl` repeats the struct's type parameters. A method can add its own, like `U` below. Without `self`, a function belongs to the type: call `Box.new(21)`, not `box.new(21)`.

```tangi title="box.tg"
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

```ts title="box.ts"
export type Box<T> = { value: T };
export const Box = {
  new<T>(value: T): Box<T> {
    return { value };
  },
  get<T>(self: Box<T>): T {
    return self.value;
  },
  map<T, U>(self: Box<T>, f: (value: T) => U): Box<U> {
    return { value: f(self.value) };
  },
};

const box = Box.new(21);
const doubled = Box.map(box, (n) => n * 2);
const answer = Box.get(doubled);
```

Tangi calls standalone functions; instances are plain objects with no prototype changes. Export the struct and its methods to give TypeScript callers a value like `Box.get(box)` alongside the `Box<T>` type. Use `export fn` for individual methods or `export impl` for the whole block. Import the struct to use its exported methods; `import { for User }` imports extensions separately.

## Package visibility

An unmarked declaration stays in its file. Use `internal` for another file in the same package and `export` for public API. The nearest package.json owns the file. Without one, use the Tangi project root. Import internal bindings normally. A public signature or re-export cannot expose an internal declaration.

```tangi title="account.tg"
export struct Account { name: string }
internal struct AccountRow { fullName: string }

export impl Account {
    fn display(self): string { self.name }
    internal fn fromRow(row: AccountRow): Account {
        Account { name: row.fullName }
    }
}
```

```ts title="account.ts"
export type Account = { name: string };
type AccountRow = { fullName: string };
export const Account = { display: (self: Account) => self.name };
// Export from this module, but omit from the package's public barrel.
export function fromRow(row: AccountRow): Account {
  return { name: row.fullName };
}
```

An inherent method defaults to its block's visibility. A method marked `export` or `internal` overrides that default but cannot exceed the owner's visibility. Put file-only methods in an unmarked block. Trait methods follow the trait contract.

Publish a public entry module such as `export { Account } from "./account"` and point the package.json exports map at its emitted JavaScript and declarations. Do not expose implementation modules via wildcard subpaths: generated modules use ordinary JavaScript exports for internal calls. This is API encapsulation, not runtime secrecy.

## Project a field

Inside a collection callback, `.active` reads the current element's field without naming the element.

```tangi title="stations.tg"
export struct Station {
    name: string,
    active: boolean,
}

export fn names(stations: Array<Station>): Array<string> {
    stations |> filter(.active) |> map(.name)
}
```

```ts title="stations.ts"
export type Station = {
  name: string;
  active: boolean;
};

export function names(stations: Array<Station>): Array<string> {
  return stations.filter((station) => station.active).map((station) => station.name);
}
```

Both return `["Bay"]` for `[{ name: "Bay", active: true }]` at the TypeScript boundary. Tangi saves repeated callback parameters; TypeScript spells them out. A numeric `active` is rejected by both signatures. Within Tangi, `struct Station` creates a nominal record, constructed with `Station { name: "Bay", active: true }`; the TypeScript alias is structural. Use Tangi's `type` when you deliberately want structural assignment.

For a single field and an outer value, `filter(.active && enabled)` checks both conditions. To compare two fields of the same element, name it explicitly: `filter((s) => s.active && s.name != "")`.

## Read a position safely

```tangi title="reading.tg"
export fn reading(xs: Array<number>, index: number): number {
    match xs[index] {
        Some(value) -> value,
        None -> -1,
    }
}
```

```ts title="reading.ts"
export function reading(xs: number[], index: number): number {
  return xs[index] ?? -1;
}
```

Both preserve a reading of `0` and return `-1` for an absent index. Tangi gives `xs[index]` the type `Option<number>` even without a TypeScript configuration. For a fixed tuple such as `("Bay", 0)`, `pair[1]` gives the number directly and `pair[2]` fails to compile. If the readings themselves can be absent, store each in a record so a missing row stays distinct from a missing reading.

## Search by value

[Try the bundle example](/playground/?example=bundles) with two lists of the same SKUs. `Array.indexOf` and `Array.contains` compare contents, so a newly constructed list can match one already in the catalog. The first matching position is `Some(index)`; a miss is `None`. Both searches skip holes in sparse JavaScript arrays, as does `Result.collect` when gathering successes or errors.

Arrays compare by length and entries. Two maps need the same keys and structurally equal values. Sets need the same members. Map keys and set members follow JavaScript membership rules, so object identity matters there; insertion order does not.

## Index a delivery by SKU

Build an index once when several screens look up products by key. Use `Array.indexBy` to retain the whole row, or `Array.toMap` when a caller needs only one projected value. A single search may be cheaper than allocating an index.

```tangi title="stock.tg"
export type Item = { sku: string, stock: number }

export fn available(items: Array<Item>): Map<string, number> {
    items |> Array.toMap(({ sku, stock }) => (sku, stock))
}

export fn catalog(items: Array<Item>): Map<string, Item> {
    items |> Array.indexBy((item) => item.sku)
}
```

```ts title="stock.ts"
export type Item = { sku: string; stock: number };
export function available(items: Item[]) {
  return new Map(items.map(({ sku, stock }) => [sku, stock] as const));
}
export function catalog(items: Item[]) {
  return new Map(items.map((item) => [item.sku, item] as const));
}
```

```ts title="main.ts"
import { available, catalog } from "#tangi/stock";
const rows = [
  { sku: "tea", stock: 5 },
  { sku: "rice", stock: 2 },
  { sku: "tea", stock: 0 },
];
const counts = available(rows);
console.log([...counts.keys()].join(","), counts.get("tea"), catalog(rows).get("rice")?.stock);
console.log(counts.has("coffee"), available([]).size);
```

```text
tea,rice 0 2
false 0
```

The last row for a key wins without moving the key. Zero means sold out; a missing key means the SKU was never delivered. If each row is a separate delivery to add up, use [a reducer](#infer-a-reducers-accumulator) instead. The tuple in `toMap` supplies both key and value, so the callback can also transform them.

## Converting strings and iterables

Convert a string to Unicode code points before using an indexed mapper.

```tangi title="labels.tg"
export fn labels(text: string): Array<string> {
    text |> String.toArray |> Array.from((ch, i) => `${i}:${ch}`)
}
```

```ts title="labels.ts"
export function labels(text: string): Array<string> {
  return Array.from(text, (ch, i) => `${i}:${ch}`);
}
```

Both return `["0:A", "1:𝄞"]` for `"A𝄞"`: code points, not UTF-16 code units or user-perceived grapheme clusters. Tangi's `Array.from` mapper accepts an array and its zero-based index, so the string conversion is explicit. TypeScript's native `Array.from` also accepts strings and other iterables directly. For other iterables in Tangi, convert them in a typed TypeScript adapter first.

Two other array contracts worth knowing: `Array.zip` stops at the shorter input; `Array.chunk` returns `[]` unless its size is a positive finite integer.

## Grouping and tuples

A comma between expressions creates a tuple. A comma inside an array stays part of that array.

```tangi title="batches.tg"
export fn readings(): Array<number> { ([1, 2]) }
export fn batch(): (Array<number>, number) { ([1, 2], 3) }
```

```ts title="batches.ts"
export function readings(): Array<number> {
  return [1, 2];
}

export function batch(): [Array<number>, number] {
  return [[1, 2], 3];
}
```

`readings()` returns `[1, 2]`; `batch()` returns `[[1, 2], 3]`. Tangi uses parentheses for tuple syntax, while TypeScript uses square brackets for both tuples and arrays. Both representations become JavaScript arrays; the distinction is in their static types. Commas nested inside records, matches or JSX text likewise do not create an outer Tangi tuple.

## Infer a reducer's accumulator

The store example computes regular and discounted cart totals in one pass. A
tuple seed supplies both accumulator types, even though it follows the callback:

```tangi title="cart.tg"
struct CartItem { price: number, discountedPrice: number, quantity: number }

export fn totals(items: Array<CartItem>): (number, number) {
    items |> Array.reduce((acc, item) => (
        acc[0] + item.price * item.quantity,
        acc[1] + item.discountedPrice * item.quantity,
    ), (0, 0))
}
```

```ts title="cart.ts"
type CartItem = { price: number; discountedPrice: number; quantity: number };

export function totals(items: CartItem[]): readonly [number, number] {
  return items.reduce<readonly [number, number]>(
    ([regular, discounted], item) => [
      regular + item.price * item.quantity,
      discounted + item.discountedPrice * item.quantity,
    ],
    [0, 0],
  );
}
```

Previously the piped form required `(acc: (number, number), item: CartItem) => ...`
to avoid “cannot infer a parameter type from bracket access”, while
`Array.reduce(items, callback, (0, 0))` inferred those types. Both forms, the
type-directed `items |> reduce(...)` form and an explicit `_` pipe hole now use the
seed before checking the callback. Existing annotations remain valid; a callback
returning a different shape or accessing an out-of-bounds tuple index is still an
error. This changes inference, not syntax or runtime evaluation order.

For `[{ price: 12, discountedPrice: 10, quantity: 2 }]`, `totals` returns `[24, 20]`;
an empty cart returns `[0, 0]`. Generated TypeScript preserves the readonly tuple
result instead of widening it to `number[]`; TypeScript consumers must not rely
on that accidental widening to mutate a Tangi tuple. Inputs without a known
collection or seed shape can still need annotations.

## Pipe a record

`.name` in `map(.name)` means each item. `_.name` means the pipe input itself.

```tangi title="reading-label.tg"
export struct Reading { station: { name: string }, value: number }

fn label(name: string, value: number): string {
    `${name}: ${value}°C`
}

export fn stationName(reading: Reading): string {
    reading |> _.station.name
}

export fn describe(reading: Reading): string {
    reading |> label(_.station.name, _.value)
}
```

```ts title="reading-label.ts"
export type Reading = { station: { name: string }; value: number };

function label(name: string, value: number): string {
  return `${name}: ${value}°C`;
}

export function stationName(reading: Reading): string {
  return reading.station.name;
}

export function describe(reading: Reading): string {
  return label(reading.station.name, reading.value);
}
```

For `{ station: { name: "Bay" }, value: -2 }`, the exports return `"Bay"` and `"Bay: -2°C"`. Explicit placeholders replace normal first-argument insertion. Tangi evaluates the pipe input once even when several placeholders use it. Direct property access is simpler for this small TypeScript example; placeholders become useful when a record arrives at the end of a longer pipeline.

## Exhaustive matching

An array match must cover every length and every possible element. Pair `[]` with `[head, ..tail]` for the common empty/nonempty split. Starting the second pattern with two elements misses singletons. A literal head restricts the values it covers, and a guarded arm can fall through.

In a named variant pattern, use each declared label at most once. In `Packed { bags: count }`, `bags` is the public field and `count` is your local binding.

Instead of a boolean flag plus a potentially stale measurement, make only the online state carry a reading.

```tangi title="sensor.tg"
export enum Sensor { Offline, Online(number), }

export fn freezing(sensor: Sensor): boolean {
    match sensor {
        Offline -> false,
        Online(value) -> value < 0,
    }
}

export const alert = freezing(Online(-2))
```

```ts title="sensor.ts"
export type Sensor = { __tag: "Offline" } | { __tag: "Online"; value: number };

export function freezing(sensor: Sensor): boolean {
  switch (sensor.__tag) {
    case "Offline":
      return false;
    case "Online":
      return sensor.value < 0;
    default: {
      const unreachable: never = sensor;
      return unreachable;
    }
  }
}

export const alert = freezing({ __tag: "Online", value: -2 });
```

Both export `alert` as `true`. Tangi supplies constructors and checks match coverage. TypeScript can enforce the same coverage with a discriminated union and a `never` check; its tagged objects are written explicitly. Add a variant and both implementations need a new branch. If you only need presence or absence, use [Option](/language/errors/#optional-readings).

Use these shapes in the [readings tutorial](/tutorials/readings/), or model pricing decisions in [checkout](/tutorials/checkout/).
