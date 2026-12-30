---
title: Who stops an overdraft?
description: Move from a single bad debit to checking every guarded call in a wallet calculation.
---

Your wallet holds 500 cents. A 300-cent debit should leave 200. A request for 600 is an ordinary decline. But if an internal posting function actually subtracts 600, the program has a bug. Keeping those two cases separate tells you where to put the check.

[Try the debit in the playground](/playground/?example=debit). Save the first block as `wallet.tg` to run it locally. Work in integer cents; the request boundary must reject fractions, invalid numbers and out-of-range amounts.

```tg title="wallet.tg"
export fn withdraw(balance: number, amount: number): number
    requires amount > 0
    requires amount <= balance
    invariant balance >= 0
    ensures result == balance - amount
    ensures result >= 0
{
    balance - amount
}

export fn payIfFunded(balance: number, amount: number): number
    requires balance >= 0
    ensures result >= 0 && result <= balance
    ensures amount > balance implies result == balance
{
    if amount > 0 && amount <= balance {
        withdraw(balance, amount)
    } else {
        balance
    }
}
```

## Read one call from top to bottom

- **Before posting**, `requires` tells the caller what to establish. A caller that passes a negative amount would turn a debit into a deposit.
- **At both ends**, `invariant` checks a fact about the inputs. A number cannot change here, so the second check is redundant in this example. With a mutable account object, a callback could invalidate a previously good balance. An invariant checks the boundary, not every intermediate write.
- **On return**, `ensures` compares `result` with the inputs. Checking only that the new balance is nonnegative would allow a function that always returned zero.

The caller declines a request by leaving the balance alone. A real checkout may return a reason in a `Result` instead. Do that when a person can correct the request; an internal guard failure is a programming error.

## Make each check fail for a different reason

Add this companion file. A property lets the compiler choose amounts, including negative requests, while a fixed example protects the exact equality boundary.

```tg title="wallet.test.tg"
import { payIfFunded } from "./wallet"

test "the last cent can be spent" {
    assert payIfFunded(500, 500) == 0
    assert payIfFunded(500, 501) == 500
}

property "an invalid request leaves the wallet alone" (amount: number) {
    const after = payIfFunded(500, amount)

    assert (amount <= 0 || amount > 500) implies after == 500
}
```

```sh
tangi check .
tangi test . --seed 73
tangi prove wallet.tg withdraw
tangi verify wallet.tg --json
```

**Known bad call.** Replace the call in the true branch with `withdraw(10, 11)`. The checker can see those numbers without running the function. Look for E061 at the call. Restore the arguments.

**Bad branch.** Remove `&& amount <= balance` from the condition. Both arguments still have the right type. The 501-cent test now reaches a runtime guard. With Z3 installed, the last command can also find a failing path without the example: a positive amount can exceed the balance. Proving `withdraw` alone would miss this because its own proof assumes the caller met its requirements.

**Bad result.** Put the branch back, then replace the subtraction in the body with `0`. The last-cent test still passes. The exact-balance guarantee fails for smaller debits. Restore the subtraction and rerun all four commands.

The solver reasons about signed 32-bit integer inputs and exact, safe intermediate results. Runtime checks see actual JavaScript values. A proof about a calculation cannot keep two requests from spending the same balance. For that, [model the order of writes](/correctness/reservations/).
