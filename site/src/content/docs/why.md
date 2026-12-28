---
title: Why Floe?
description: See where Floe adds checks to a TypeScript project, where it stays out of the way, and how to adopt one module at a time.
---

Imagine a checkout with three fields: `isPaying`, `isPaid` and an optional `receipt`. What should a component render if both flags are true? What if payment succeeded but the receipt is missing?

We wanted to describe the valid combinations once and have the compiler point out every decision that needs updating when those combinations change. Floe brings that style of programming to a TypeScript codebase without asking the team to change frameworks.

## Start with the possible states

A checkout is a cart, a payment in progress, **or** a completed payment with a receipt. A tagged type (also called an algebraic data type, or ADT) gives each case its own data. Here is the same decision in both languages.

```floe title="status.fl"
export enum Status { Cart, Paying, Paid(string), }

export fn message(status: Status): string {
    match status {
        Cart -> "Review cart",
        Paying -> "Processing",
        Paid(receipt) -> `Receipt: ${receipt}`,
    }
}
```

```ts title="status.ts"
export type Status = { kind: "cart" } | { kind: "paying" } | { kind: "paid"; receipt: string };

export function message(status: Status): string {
  switch (status.kind) {
    case "cart":
      return "Review cart";
    case "paying":
      return "Processing";
    case "paid":
      return `Receipt: ${status.receipt}`;
  }
}
```

Try adding `Refunded` to the Floe type. `floe check status.fl` reports the missing case at the match. Add an arm to decide what the customer sees. A catch-all would hide that reminder, so use one only when a shared default is intentional.

Strict TypeScript catches the incomplete switch here too: the function promises to return a string. Floe checks match coverage directly, even when you infer the return type. The TypeScript examples on this site are handwritten alternatives, **not** a promise about the compiler's internal representation.

## What changes in a TypeScript project?

1. **Write a module.** Put a decision in a `.fl` file. Use [patterns](/language/data/) to inspect values, [Option and Result](/language/errors/) for missing data and failures, and [pipes](/language/tour/) to connect functions.
2. **Check and build.** Floe checks the module and emits TypeScript (TSX for JSX). Your existing tools can compile that output. For a JavaScript package, use `floe build src/ --emit js` to produce ESM, declarations and source maps.
3. **Keep the caller.** Import the function from a TypeScript service, test or UI. There's no Floe runtime to ship. Dependencies your module imports are still your application's dependencies.

For example, React can own rendering, hooks, event types and requests. Floe can decide what happens when the user submits a cart twice. The [checkout tutorial](/tutorials/checkout/) uses the same TypeScript caller with either implementation.

## What stays your responsibility?

- **External data.** A type declaration doesn't validate a server response. Validate untrusted data before turning it into domain values.
- **Complex library types.** Keep framework-specific generics, overloads and element-specific event handlers in TypeScript when Floe can't represent them precisely. Start with a small [typed boundary](/projects/interop/).
- **Adoption risk.** This is an experimental independent fork with public compiler downloads and private source. Pin the version, check your TypeScript callers and keep a rollback path. For straightforward UI glue, staying in TSX may be simpler.

[Build your first module](/start/) or [compare the two tutorial projects](/tutorials/).
