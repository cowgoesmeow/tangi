---
title: Keep escrow out of withdrawals
description: Prove that a partial payout respects the hold, conserves money and pays as much as allowed.
---

A seller has 1,000 cents, of which 300 are reserved for a dispute. A request for 400 works. A request for 900 also succeeds, leaving only 100 behind. The account never goes negative, so the existing overdraft test stays green.

## Write the promise before the fix

The product allows partial withdrawals. The payout may never exceed the request. The remaining balance must cover the hold. And there must be a reason to pay less: either we met the request or the remaining balance is exactly the hold. Without that last condition, a function that always pays zero could pass.

Save `escrow.tg`. Keep the functions together and leave tests in a separate file.

```tg title="escrow.tg"
export fn payout(balance: number, held: number, ask: number): number {
    if ask > balance - held { balance - held } else { ask }
}

fn admitted(balance: number, held: number, ask: number): boolean {
    held >= 0 && balance >= held && ask >= 0
}

fn protectedFunds(balance: number, held: number, ask: number, sent: number): boolean {
    sent >= 0 && sent <= ask && balance - sent >= held &&
        (sent == ask || balance - sent == held)
}

export fn remaining(balance: number, held: number, sent: number): number {
    balance - sent
}

fn canDebit(balance: number, held: number, sent: number): boolean {
    held >= 0 && sent >= 0 && sent <= balance - held
}

fn conserved(balance: number, held: number, sent: number, left: number): boolean {
    left >= held && left + sent == balance
}
```

## Ask for a counterexample

Install [Z3](https://github.com/Z3Prover/z3/releases) locally. Tangi invokes `z3` from your path. It doesn’t call a remote service.

```sh
z3 -version
tangi prove escrow.tg payout --requires admitted --ensures protectedFunds
tangi prove escrow.tg remaining --requires canDebit --ensures conserved
```

Expect `proved` twice. For our 900-cent request the first function pays 700 and the second leaves 300. Why two proofs? A correct payment decision won’t help if the ledger subtracts the **requested** amount. The second check constrains the implementation of the debit, rather than merely rearranging an equation about the first function.

Replace the payout body with `if ask > balance { balance } else { ask }`. Rerun the first command with `--json`. The solver can pick a different witness, but look for a `counterexample` where `balance - result < held`. Restore the hold. Now change the debit to `balance - sent + 1`. The hold stays covered but the second proof fails: we created a cent. Undo that edit too.

## Check the connection

```tg title="ledger.test.tg"
import { payout, remaining } from "./escrow"

test "debit the approved amount, not the request" {
    const sent = payout(1000, 300, 900)
    assert sent == 700
    assert remaining(1000, 300, sent) == 300
    assert payout(300, 300, 1) == 0
}
```

Run `tangi test ledger.test.tg`. Proving each function in isolation leaves the wiring unchecked. This test catches an adapter passing the requested amount instead of the payout. You can also [verify a caller and its local calls](/correctness/withdrawal/) when they fit the proof language.

## Read the scope before shipping

The proof uses signed 32-bit integer inputs, with exact safe sums and differences. The preconditions rule out negative requests and impossible holds. Enforce those at the application boundary: a JavaScript `number` can also be fractional or infinite. A missing solver, unsupported expression, inconsistent precondition or unknown result is not a proof. Neither proof says a second withdrawal can’t race the first.

Here the promise fixes the exact payout. What if the rule leaves room for more than one price? [Compare an agent’s rewrite with a reviewed baseline](/correctness/refactor/).
