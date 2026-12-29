---
title: Build a checkout state machine
description: Model legal checkout states in Tangi and drive them from a TypeScript UI.
---

Build a small checkout reducer that a TypeScript UI can call without a framework or runtime dependency. You'll model the states, handle every action, then run successful and rejected transitions through the same consumer.

## 1. Create a project

Follow [Get started](/start/) to install the pinned Tangi compiler and Bun. From the directory containing your `mise.toml`, run:

```sh
tangi init checkout-demo
cd checkout-demo
bun install
```

Follow the [package import setup](/start/#package-imports) for this new project. This is the checkout's domain model, not a payment processor: a trusted payment adapter would dispatch confirmation after verifying the provider's response.

## 2. Define the states and transitions

Use three states instead of independent flags such as `isPaying` and `isPaid`:

| State    | Data it owns      | Allowed actions           |
| -------- | ----------------- | ------------------------- |
| `Cart`   | None              | Submit a positive total   |
| `Paying` | Total             | Confirm payment or cancel |
| `Paid`   | Total and receipt | None; terminal state      |

There is no “paying and paid” combination, and no paid state without a receipt. A receipt belongs to `Paid`, not an optional field on every checkout. Amounts here are integer cents; this example only enforces positivity, not a complete money-validation policy.

Save the Tangi implementation as `src/checkout.tg`. The TypeScript tab is a complete alternative. Save only the Tangi version for now. Both export the same callable API: use the factories rather than constructing their differently represented variants in your UI.

```tangi title="checkout.tg"
export enum Checkout { Cart, Paying(number), Paid(number, string), }
export enum Action { Submit(number), Confirm(string), Cancel, }
export struct Transition { state: Checkout, message: string }

export fn initial(): Checkout { Cart }
export fn submit(total: number): Action { Submit(total) }
export fn confirm(receipt: string): Action { Confirm(receipt) }
export fn cancel(): Action { Cancel }

export fn transition(state: Checkout, action: Action): Transition {
    match state {
        Cart -> match action {
            Submit(total) -> if total > 0 {
                Transition { state: Paying(total), message: "Payment started" }
            } else {
                Transition { state, message: "Rejected: total must be positive" }
            },
            Confirm(_) -> Transition { state, message: "Rejected: no payment in progress" },
            Cancel -> Transition { state, message: "Rejected: nothing to cancel" },
        },
        Paying(total) -> match action {
            Submit(_) -> Transition { state, message: "Rejected: payment already in progress" },
            Confirm(receipt) -> Transition { state: Paid(total, receipt), message: "Payment confirmed" },
            Cancel -> Transition { state: Cart, message: "Payment cancelled" },
        },
        Paid(_, _) -> Transition { state, message: "Rejected: checkout already paid" },
    }
}

export fn describe(state: Checkout): string {
    match state {
        Cart -> "Cart",
        Paying(total) -> `Paying ${total}`,
        Paid(total, receipt) -> `Paid ${total} (${receipt})`,
    }
}
```

```ts title="checkout.ts"
export type Checkout =
  | { kind: "cart" }
  | { kind: "paying"; total: number }
  | { kind: "paid"; total: number; receipt: string };
export type Action =
  | { kind: "submit"; total: number }
  | { kind: "confirm"; receipt: string }
  | { kind: "cancel" };
export type Transition = { state: Checkout; message: string };

export const initial = (): Checkout => ({ kind: "cart" });
export const submit = (total: number): Action => ({ kind: "submit", total });
export const confirm = (receipt: string): Action => ({ kind: "confirm", receipt });
export const cancel = (): Action => ({ kind: "cancel" });

function unreachable(value: never): never {
  throw new Error(`Unhandled variant: ${JSON.stringify(value)}`);
}

export function transition(state: Checkout, action: Action): Transition {
  switch (state.kind) {
    case "cart":
      switch (action.kind) {
        case "submit":
          return action.total > 0
            ? { state: { kind: "paying", total: action.total }, message: "Payment started" }
            : { state, message: "Rejected: total must be positive" };
        case "confirm":
          return { state, message: "Rejected: no payment in progress" };
        case "cancel":
          return { state, message: "Rejected: nothing to cancel" };
        default:
          return unreachable(action);
      }
    case "paying":
      switch (action.kind) {
        case "submit":
          return { state, message: "Rejected: payment already in progress" };
        case "confirm":
          return {
            state: { kind: "paid", total: state.total, receipt: action.receipt },
            message: "Payment confirmed",
          };
        case "cancel":
          return { state: initial(), message: "Payment cancelled" };
        default:
          return unreachable(action);
      }
    case "paid":
      switch (action.kind) {
        case "submit":
        case "confirm":
        case "cancel":
          return { state, message: "Rejected: checkout already paid" };
        default:
          return unreachable(action);
      }
    default:
      return unreachable(state);
  }
}

export function describe(state: Checkout): string {
  switch (state.kind) {
    case "cart":
      return "Cart";
    case "paying":
      return `Paying ${state.total}`;
    case "paid":
      return `Paid ${state.total} (${state.receipt})`;
    default:
      return unreachable(state);
  }
}
```

The outer match selects a state; each inner match accounts for every action that matters in that state. `Paid` is terminal, so its arm rejects all actions without inspecting them. Invalid actions return the original state with an explanation instead of throwing or silently succeeding. Record shorthand (`state`) preserves the original state; explicit fields construct the changed state. `describe` also handles every state, so a UI can render a label without inspecting generated tags.

TypeScript can express the same guarantees with discriminated unions. Its `never` helper makes forgotten switch cases a type error under strict checking. Tangi checks match coverage directly; the TypeScript version uses explicit checks to name the unhandled value. Neither version validates arbitrary JSON or proves that a receipt came from a payment provider.

## 3. Build and connect a TypeScript UI boundary

```sh
bun run build
```

Create `main.ts` in the project root. Treat `dispatch` as the boundary your button handlers and payment adapter call: apply the transition, store the returned state, and render its message and label.

```ts title="main.ts"
import {
  initial,
  submit,
  confirm,
  cancel,
  transition,
  describe,
  type Action,
} from "#tangi/checkout";

let state = initial();
function dispatch(action: Action): void {
  const result = transition(state, action);
  state = result.state;
  console.log(`${result.message} | ${describe(state)}`);
}

console.log(describe(state));
dispatch(confirm("too-early"));
dispatch(submit(0));
dispatch(submit(42));
dispatch(submit(42));
dispatch(cancel());
dispatch(submit(42));
dispatch(confirm("receipt-001"));
dispatch(cancel());
```

```sh
bun main.ts
```

Exact stdout:

```text
Cart
Rejected: no payment in progress | Cart
Rejected: total must be positive | Cart
Payment started | Paying 42
Rejected: payment already in progress | Paying 42
Payment cancelled | Cart
Payment started | Paying 42
Payment confirmed | Paid 42 (receipt-001)
Rejected: checkout already paid | Paid 42 (receipt-001)
```

The early confirmation, zero total, duplicate submit, and cancellation after payment are deliberately invalid. None changes the current state. Cancelling an in-progress payment does return to the cart.

To run the handwritten TypeScript alternative, save `checkout.ts` and change only the import in `main.ts` from `"#tangi/checkout"` to `"./checkout.ts"`. Run `bun main.ts` again: stdout is identical. Bun executes TypeScript but does not type-check it; use your application's strict TypeScript check for the handwritten implementation.

## 4. See what happens when the model grows

Try adding `Refunded(number)` to the Tangi `Checkout` declaration, then run `bun run build` again. Both `transition` and `describe` have uncovered states: the build reports non-exhaustive matches. Decide which actions a refunded checkout accepts and how the UI displays it before implementing those arms. Adding an action variant requires revisiting the inner action matches for `Cart` and `Paying`; the terminal `Paid` policy intentionally rejects new actions too. Avoid a wildcard _state_ arm: it would hide feedback when the state model grows.

In the TypeScript alternative, adding a corresponding union member makes the remaining value incompatible with `never` at the exhaustiveness checks when you type-check. The guarantee comes from the union and checking discipline, not from `switch` alone.

These types rule out contradictory shapes in checked code; they do not prevent someone from directly creating a valid-looking `Paid` variant or bypassing types with unvalidated input. Keep provider verification and untrusted-data validation at the application's boundary. This toy model also omits failures, retries, and asynchronous cancellation races; model those explicitly before using it for real payments.

Next: [connect a React project](/projects/interop/#react-projects) or [build a readings pipeline](/tutorials/readings/).
