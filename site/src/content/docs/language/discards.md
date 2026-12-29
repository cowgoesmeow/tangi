---
title: Discarded effects
---

A bare `Promise` or `Result` in statement position usually means a missing step. Tangi reports warning **W009** for a discarded promise and the existing error **E006** for an unhandled result. W009 does not block compilation; E006 does. They apply at module scope, before a block’s final expression, and in test expression statements.

## Checkout: do not skip validation

```tangi title="checkout.tg"
export fn checkout(validation: Result<string, string>): Result<string, string> {
    const title = validation?
    Ok(title)
}
```

```ts title="checkout.ts"
export type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };

export function checkout(validation: Result<string, string>): Result<string, string> {
  if (!validation.ok) return validation;
  const title = validation.value;
  return { ok: true, value: title };
}
```

Writing `validation` as a statement before `Ok("done")` fails with E006: checkout would report success even when validation returned `Err`. Use `?` to propagate failure, or `match` to choose a local recovery. Returning the result directly also transfers responsibility to the caller.

## Confirmation: wait, then handle failure

```tangi title="confirm.tg"
export async fn confirm(save: () -> Promise<Result<string, string>>): Result<string, string> {
    const receipt = save().await?
    Ok(receipt)
}
```

```ts title="confirm.ts"
export type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };

export async function confirm(
  save: () => Promise<Result<string, string>>,
): Promise<Result<string, string>> {
  const result = await save();
  if (!result.ok) return result;
  const receipt = result.value;
  return { ok: true, value: receipt };
}
```

Writing `save()` before a success expression warns with W009: confirmation can finish before saving finishes. Writing `save().await` in the same statement position fails with E006: waiting alone does not handle a resolved `Err`. Await and then propagate or match the result. A rejected promise is separate from a domain `Err`; `?` does not catch rejection.

A final expression is the block’s return value, not a discard. Returning a promise or result, retaining it in a binding, propagating with `?`, matching it to an ordinary value, and awaiting a promise that resolves to an ordinary value do not produce these diagnostics.

## Explicit opt-out

Use the existing immutable binding syntax when ignoring the value is intentional:

```tangi title="ignore.tg"
export fn ignoreValidation(validation: Result<string, string>): number {
    const _ignoredValidation = validation
    0
}
```

```ts title="ignore.ts"
export type Result<T, E> = { ok: true; value: T } | { ok: false; error: E };

export function ignoreValidation(validation: Result<string, string>): number {
  const _ignoredValidation = validation;
  return 0;
}
```

The exact opt-out is an ordinary underscore-prefixed binding, for example `const _ignored = expression` or `const _ignoredValidation = expression`. Bare `const _ = expression` is not valid binding syntax. No new discard operator is needed. Ordinary named bindings retain the value for later use and do not warn either; these diagnostics are not an unused-binding or whole-program effect analysis.

For a promise, `const _ignored = save()` does **not** wait, cancel work, handle rejection, or handle a resolved `Err`. Use it only when that responsibility intentionally belongs elsewhere. For a result it ignores both success and failure. Prefer handling the value when correctness depends on it.

The runnable-source examples are in `examples/todo-app/src/discards.tg`; checkout validation and confirmation ordering also appear in the store and Hono examples.
