---
title: Records and variants
---

Use records for fields that belong together, tuples for small positional groups, and variants for mutually exclusive states.

Nullable data uses `T | null`, where null is a singleton value, not absence.
For example, `string | null` accepts text or null; `Option<string | null>` also
accepts `None`. `Some(null)` is present. Use [explicit conversions](/language/errors/)
when an external API intentionally treats null as missing.

Tangi separates structural aliases from nominal data:

- `type Name = RHS` names an existing **structural** type: record shapes, function types, generic applications, intersections, `typeof` and unions such as `string | number` or `"draft" | "sent"`.
- `struct Name<T> { field: T }` declares a **nominal record**, constructed with `Name { field: value }`. There is no `=`.
- `enum Name<T> { A, B(T), C { value: T }, }` declares **nominal variants**, separated by commas. A single-variant wrapper is `enum Id { Id(string), }`.
- `brand ProductId = number` prevents an ordinary quantity from turning into a product ID. Use `#[opaque]` when only the module that defines a type should construct it.

Call a method as `user.display()` or `User.display(user)`. If a standalone function has the same name, `user |> display` calls that function. Qualifying the method makes the choice explicit.

Aliases must expand to a finite type. For recursive records, use a nominal definition such as `struct Tree { children: Array<Tree> }`.

## Choose what can change

Records are mutable by default. Mark stable fields `readonly` instead of assuming every object is immutable. A `readonly` literal preserves a deliberately read-only value; a mutable annotation does not clone a foreign readonly array. Copy only when the caller really needs an independent editable value.

```tangi title="profile.tg"
struct Profile { readonly id: number, name: string, note: Option<string> }

fn rename(profile: Profile, name: string): Profile {
    profile.name = name
    profile
}

const labels = readonly ["draft", "sent"]
```

```ts title="profile.ts"
interface Profile {
  readonly id: number;
  name: string;
  note?: string;
}
function rename(profile: Profile, name: string): Profile {
  profile.name = name;
  return profile;
}
const labels = ["draft", "sent"] as const;
```

Try changing `profile.id` in `rename`: the stable ID is not editable. Updating `name` changes the original object; it does not create an independent copy. Use `Profile { ...profile, name }` when keeping the previous snapshot matters. The readonly labels keep a fixed set of choices rather than an editable string list.

An `Option<T>` record field is optional: omission means absence. A field typed `T | null` remains required, and null is a present value. For `Option<string | null>`, omission, null and text are three distinct states. This lets a settings screen distinguish “not loaded” from “loaded with no nickname” without inventing a sentinel string.

## Describe the values a field can hold

Use native `T | U` syntax for alternatives, including literal choices such as `"draft" | "sent"`. Don't replace a union with a wider string just to get a call through the checker. `unknown` is useful at an unvalidated boundary; `never` describes a path that cannot return, such as a throw.

`Type.keys<T>()` and `Type.fields<T>()` describe closed, nonopaque records without maintaining a second hand-written field list. For `type Method = "GET" | "POST"`, `Type.values<Method>()` provides the finite choices and `Type.is<Method>(value)` checks membership. Runtime `Type.is` supports primitives and supported finite literal sets, not arbitrary records. `Type.values` also supports finite numeric and Boolean literal choices; `Type.values<boolean>()` yields the two Boolean choices.

```tangi title="methods.tg"
type Method = "GET" | "POST"

export fn methods(): Array<Method> { Type.values<Method>() }
export fn allowedMethod(value: unknown): boolean { Type.is<Method>(value) }
```

```ts title="methods.ts"
type Method = "GET" | "POST";
export function methods(): Array<Method> {
  return ["GET", "POST"];
}
export function allowedMethod(value: unknown): boolean {
  return value === "GET" || value === "POST";
}
```

Use `methods()` to populate the selector and `allowedMethod(input)` to reject a stale or unexpected choice. Add `"PUT"` to the alias: both the choices and the membership check follow the same declaration. Try a number as input too; widening a type annotation is not validation.

Use a codec at a serialized record boundary when you need decoding and an explicit wire format; a type annotation alone does not validate a payload.

## Keep a cart edit from changing the product

A product ID and the quantity in a cart both arrive as numbers. Mixing up the two can update the wrong line, and a negative quantity should never reach checkout. Give the ID its own type, and put the quantity check where every caller has to pass it.

```tg
export brand ProductId = number

#[validate((n) => n > 0, message: "Choose at least one item", code: "quantity")]
export brand Quantity = number

#[derive(Eq, Patch)]
#[patch(only: [quantity])]
export struct Line {
    id: ProductId,
    quantity: Quantity,
    gift: boolean = false,
}
```

`ProductId(42)` is still the number `42` at runtime. `Quantity(3)` returns a `Result`: the UI can display the issue without updating the cart. Inside a function that already returns a compatible `Result`, `const qty = Quantity(raw)?` exits on failure. If a second check needs to consult a warehouse, add another `#[validate(checkStock)]` after the cheap check. An async validator makes construction async; await the result before propagating it.

```tg
fn revise(saved: Line, qty: Quantity): Line {
    saved.patch({ quantity: qty })
}
```

For a local edit, `saved.patch({ quantity: qty })` is enough. An explicit `Mutation<Line>` helps when the form sends only changed fields. `Line.diff(before, after)` is sparse before-and-after history, not input to `patch`; `patchWithChanges` returns `{ value, changes }` together. Even a modified draft ID cannot enter this patch. Omitting a field leaves it alone: a gift does not lose its wrapping just because someone changed the count.

In TypeScript, type your form as `Line.Input`, then call `Line(input)` to fill in `gift`. In Tangi, use the same defaults in `Line { id, quantity }`. When sharing a record with another team, project into a smaller type instead of copying the entire object:

```tg
struct PickListEntry { id: ProductId, quantity: Quantity }

fn forWarehouse(line: Line): PickListEntry {
    PickListEntry { ...line }
}
```

Only the two declared fields cross that boundary. This matters even if you marked another field `#[sensitive]`: the marker hides values in `Debug.inspect`, not in a JSON response.

## Let the buyer override a sensible default

Most receipts go to the buyer. Asking everyone for a second address adds friction, but a gift order needs an override. Declare the fallback next to the field rather than repeating it in every checkout form.

```tg
export struct Receipt {
    buyer: string,
    recipient: string = self.buyer,
    copies: number = 1,
}

fn emailOnly(address: string): Receipt {
    Receipt { buyer: address, copies: 0 }
}
```

Defaults run once, in field order. `self.buyer` is available because it comes first. The explicit `0` survives. If the buyer changes later, the recipient stays as chosen at checkout. Use a method instead if the recipient should always follow the buyer.

```ts
import { Receipt } from "./receipt";

const gift: Receipt.Input = { buyer: "a@example.org", recipient: "b@example.org" };
const receipt = Receipt(gift);
console.log(receipt.copies); // 1
```

## Check what a hot loop actually emits

Suppose a dashboard converts thousands of packet sizes to bits. Keep the units visible in the source, then ask the compiler whether the conversion still needs a function call.

```tg
#[inline]
fn bits(bytes: number): number { bytes * 8 }

export fn packetSizes(bytes: Array<number>): Array<number> {
    bytes |> Array.map((size) => bits(size))
}
```

Run `tangi build src --explain-optimizations` to see which calls changed and why others stayed. `#[inline]` is a request. Combining two array passes, for example, could change which callback throws first. The compiler keeps separate passes when it cannot preserve the order of effects.

For a comparison, build again with `tangi build src --no-optimize --out-dir baseline`. Run both outputs on the same input before timing them. An explanation records a compiler decision, not a speedup. Add `--json` to the explanation command for machine-readable locations and reasons.

## Is the draft still clean?

`saved == edited` asks whether two objects are the **same JavaScript object**. A freshly rebuilt line fails that test even if nothing changed. Use `saved.eq(edited)` or `saved |> Line.eq(edited)` for the values. `#[derive(Eq)]` supplies that comparison; `#[derive(Patch)]` works independently.

When upgrading, review each comparison that needs `.eq()` rather than identity. To see what the compiler generated, run `tangi expand src/cart.tg --symbol Line`. Apply changes manually and run the same callers before switching the package entry.

## Put urgent orders first

Sort the queue by priority descending, then by arrival ascending. The second key breaks ties without reversing the order of every group. Equal pairs keep their original order and the original array stays available for the chronological view.

```tg
struct Ticket { priority: number, arrival: number }

fn urgentFirst(rows: Array<Ticket>): Array<Ticket> {
    Array.sortWith(rows, [Compare.desc((t) => t.priority), Compare.asc((t) => t.arrival)])
}
```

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
an empty cart returns `[0, 0]`. The generated return type is `[number, number]`,
so a TypeScript caller can update a total but cannot read a third slot.
Expose `Readonly<[number, number]>` if callers should only read the totals.
Inputs without a known collection or seed shape can still need annotations.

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
