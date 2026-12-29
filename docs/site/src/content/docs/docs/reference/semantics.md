---
title: Language semantics
---

This reference specifies the observable behavior of the core language. [Syntax](/docs/reference/syntax/) describes the forms a program can use. The two examples below form one program: save them as `reading.tg` and `main.tg` in the same directory.

Parentheses group an expression. In `([1, 2])` the comma belongs to the array, so the result is still an array. In `([1, 2], 3)` the comma after the array creates a tuple. Commas in JSX text do not separate tuple elements.

## Inference and generic parameters

A binding without a type annotation takes its type from its initializer. The last expression of a block supplies its value. This applies to exported functions too: changing a body can change its inferred public return type. An explicit annotation checks the body against a declared result and exposes that type to callers, even if the body constructs only one variant.

For an imported TypeScript property `enabled?: boolean | undefined`, the Tangi field is `Option<boolean>`. Reading `false` gives `Some(false)`; reading an omitted or `undefined` property gives `None`. When passing this field back to an optional parameter object, `None` omits the key.

Null is a present singleton value. A required TypeScript `T | null` remains
`T | null`; `T | null | undefined` reads as `Option<T | null>`, including in
promises, callbacks and collections. `Some(null)` erases to null and differs
from `None`, which erases to undefined. Option operations test undefined only,
not truthiness or nullishness. `false`, zero, NaN and empty text remain present.
Use `Option.fromNullable` to collapse null deliberately and `Option.toNullable`
to adapt absence to a null-only destination.

A required key remains required even if its value is undefined. Reading a
container does not prove membership; use membership when a stored undefined
and a missing entry are ambiguous. Explicit `Settable` represents patch intent,
not a nullable read. Undefined-capable `Some` payloads and null- or
undefined-capable `Value` payloads are rejected because erasure loses their states.

Presence checks and optimizations must preserve evaluation order. Nullish
coalescing or optional chaining is suitable only when null is excluded and
effects are preserved. `Option.unwrapOr` evaluates its fallback eagerly; use
`unwrapOrElse` for a deferred fallback. A computed operand is evaluated once,
without moving a read across a guard, callback, suspension, default, getter or
exception boundary.

```tangi
export enum Reading { Missing, Measured(number), }

struct Box<T> { value: T }

fn unpack<T>(box: Box<T>): T { box.value }

export fn measure(value: number): Reading {
    Measured(unpack(Box { value }))
}

export const absent: Reading = Missing

export fn positive(reading: Reading): Result<number, string> {
    match reading {
        Measured(n) when n > 0 -> Ok(n),
        Measured(_) -> Err("nonpositive"),
        Missing -> Err("missing"),
    }
}
```

A type parameter stands for one type throughout its declaration. The body of `unpack` must work for every permitted `T`; returning `0` instead of `box.value` would fail. Each call chooses its own substitution. Here the supplied field fixes `Box`'s `T` to `number`, so `unpack` returns a number. For a record with multiple occurrences of `T`, explicit fields and fields supplied by a spread must agree. An explicit field takes precedence over the same field in the spread.

A transparent alias of a record accepts the same brace constructor as the record itself. For example, `type Count = Box<number>` lets you write `Count { value: 3 }`. A renamed import or re-export preserves the original field types and defaults. An alias cannot make an opaque record constructible outside its defining module.

## Selection and coverage

`match` evaluates its subject once and tries arms in source order. A successful pattern binds names for that arm's guard and body. Guards must be boolean. A tuple pattern requires a compatible tuple subject. A false guard resumes the search; only the selected body runs. The first arm above cannot cover every `Measured` value because its guard can fail. Removing the second arm makes the match non-exhaustive. `_` ignores a value; it binds no name. Positional and named variant patterns must follow their declaration's shape. Named fields must be declared and unique, even when you bind them to aliases. Array matches must cover every possible length and element: `[]` and `[_, _, .._]` miss singletons, and `[]` and `[true, .._]` miss lists starting with `false`.

An `if` expression requires a boolean condition. An `else if` tests its condition only when all preceding conditions failed. The final `else` supplies the remaining case. As with `match`, the selected branch supplies the value and each branch must satisfy the expected result type.

The subject determines which constructors you can match. For example, if `Ready(number)` belongs to `State`, use `Ready(n)` on a `State`, not on the number it carries. A later `_` arm cannot make an invalid constructor legal. Match a record's fields directly. Tangi checks exhaustiveness but does not warn about every shadowed arm; put more specific cases first.

## Calls, pipes and propagation

```tangi
import { absent, measure, positive } from "./reading"

struct Sample { value: number, offset: number }

fn adjust(value: number, offset: number): number { value + offset }

export fn report(value: number, offset: number): Result<number, string> {
    const sample = Sample { value, offset }
    const valid = sample |> adjust(_.value, _.offset) |> measure |> positive?

    Ok(valid * 2)
}

export fn missing() { positive(absent) }
```

1. Evaluate the pipe input once. With no explicit slot, insert it as the first argument: `x |> f(y)` means `f(x, y)`. In a stage with slots, substitute the input for `_` and project its fields for `_.field`; do not insert an extra argument. `.field` instead denotes an accessor callback. Nested pipes and closures have their own placeholder scope.
2. Evaluate stage arguments in source order after the input. Here `adjust` receives the two fields, then `measure` receives the sum and `positive` receives the reading. [Named arguments](/docs/guide/functions/) select parameters, not evaluation order within a pipe.
3. Outside `collect`, `?` unwraps `Ok` or `Some`. On `Err` or `None` it exits the enclosing function with the failure instead of evaluating later expressions. The return context must support the corresponding failure. `?` does not catch JavaScript exceptions. A [collect block](/docs/guide/error-handling/) instead accumulates independent failures.

`report(3, -1)` yields `Ok(4)`. `report(1, -1)` yields `Err("nonpositive")` without doubling the value. `missing()` yields `Err("missing")`.

## Modules and trust

A file defines a module. Only exported names are available to importers. `Box` and `unpack` stay private, while `missing` publishes its inferred result. An import alias changes the local binding, not the originating declaration. Names used in an imported signature resolve in the producer's scope. A re-export forwards a binding without introducing a local one. `export default` selects one bound name, not an arbitrary expression.

Relative TypeScript calls are direct by default. Calls through untrusted package imports wrap failures in `Result`; `import trusted` opts into direct calls without disabling type checking. Trust does not validate runtime data. Use a typed adapter or explicit validation at an external boundary. A shared module checked in multiple configured environments must expose compatible public types in each, even if its internal values differ.
