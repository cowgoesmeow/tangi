---
title: Why Tangi?
description: See where Tangi adds checks to a TypeScript project, where it stays out of the way, and how to adopt one module at a time.
---

Imagine a checkout with three fields: `isPaying`, `isPaid` and an optional `receipt`. What should a component render if both flags are true? What if payment succeeded but the receipt is missing?

We wanted to describe the valid combinations once and have the compiler point out every decision that needs updating when those combinations change. Tangi brings that style of programming to a TypeScript codebase without asking the team to change frameworks.

## Start with the possible states

A checkout is a cart, a payment in progress, **or** a completed payment with a receipt. A tagged type (also called an algebraic data type, or ADT) gives each case its own data. Here is the same decision in both languages.

```tangi title="status.tg"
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

Try adding `Refunded` to the Tangi type. `tangi check status.tg` reports the missing case at the match. Add an arm to decide what the customer sees. A catch-all would hide that reminder, so use one only when a shared default is intentional.

Strict TypeScript catches the incomplete switch here too: the function promises to return a string. Tangi checks match coverage directly, even when you infer the return type. The TypeScript examples on this site are handwritten alternatives, **not** a promise about the compiler's internal representation.

## What changes in a TypeScript project?

1. **Write a module.** Put a decision in a `.tg` file. Use [patterns](/language/data/) to inspect values, [Option and Result](/language/errors/) for missing data and failures, and [pipes](/language/tour/) to connect functions.
2. **Check and build.** Tangi checks the module and emits TypeScript (TSX for JSX). Your existing tools can compile that output. For a JavaScript package, use `tangi build src/ --emit js` to produce ESM, declarations and source maps.
3. **Keep the caller.** Import the function from a TypeScript service, test or UI. There's no Tangi runtime to ship. Dependencies your module imports are still your application's dependencies.

For example, React can own rendering, hooks, event types and requests. Tangi can decide what happens when the user submits a cart twice. The [checkout tutorial](/tutorials/checkout/) uses the same TypeScript caller with either implementation.

## What stays your responsibility?

- **External data.** A type declaration doesn't validate a server response. Validate untrusted data before turning it into domain values.
- **Complex library types.** Keep framework-specific generics, overloads and element-specific event handlers in TypeScript when Tangi can't represent them precisely. Start with a small [typed boundary](/projects/interop/).
- **Adoption risk.** Tangi is experimental. Version 0.39.0 is not published yet; [use an authorized source checkout](/start/#use-from-source). Keep the compiler version fixed, check your TypeScript callers and retain a rollback path. For straightforward UI glue, staying in TSX may be simpler.

[Build your first module](/start/) or [compare the two tutorial projects](/tutorials/).
