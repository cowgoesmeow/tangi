---
title: Where did the transfer fee go?
description: Catch a missing ledger entry without treating an ordinary declined transfer as a crash.
---

A customer sends 700 cents. Their friend confirms that 700 arrived. Your test checks the recipient’s balance and passes. At reconciliation the ledger is short by one cent for every paid transfer. Why didn’t the recipient notice?

## Follow all three accounts

The sender pays the fee on top. With 1,000 cents in the sender’s account, 200 in the recipient’s and 9 in fees, the total starts at 1,209. It must end there too. Keep this calculation separate from writing the ledger so a failed check cannot leave half a transfer committed.

Save `wallet.test.tg`. Assume the request boundary has already checked that amounts are small integer cents and the two accounts are distinct.

```tg title="wallet.test.tg"
struct Ledger {
    sender: number,
    receiver: number,
    fees: number,
}

fn post(book: Ledger, amount: number, fee: number): Ledger {
    Contract.requires(amount > 0 && fee >= 0, "bad transfer terms")
    Contract.requires(book.sender >= amount + fee, "unfunded posting")
    const left = book.sender - amount - fee
    Contract.invariant(left >= 0, "sender overdrawn")
    const next = Ledger {
        sender: left,
        receiver: book.receiver + amount,
        fees: book.fees + fee,
    }
    const before = book.sender + book.receiver + book.fees
    const after = next.sender + next.receiver + next.fees
    Contract.ensures(after == before, "ledger out of balance")
    next
}

fn transfer(book: Ledger, amount: number, fee: number): Result<Ledger, string> {
    if amount <= 0 || fee < 0 { Err("invalid terms") }
    else if amount + fee > book.sender { Err("insufficient funds") }
    else { Ok(post(book, amount, fee)) }
}

test "a paid transfer books the fee separately" {
    const book = Ledger { sender: 1000, receiver: 200, fees: 9 }
    const paid = post(book, 700, 1)
    assert paid.receiver == 900
    assert paid.sender == 299
    assert paid.fees == 10
    assert match transfer(book, 1000, 1) {
        Err(message) -> message == "insufficient funds",
        Ok(_) -> false,
    }
}
```

```sh
tangi test wallet.test.tg
```

Expect the test to pass. Spending the full 1,000 **plus** a fee is a normal decline. A caller can display the `Err` and invite the customer to send less. Reaching `post` with those same terms means an internal caller skipped a check. That’s when you want a loud failure.

## Reproduce the missing cent

Change `fees: book.fees + fee` to `fees: book.fees`. Run the test again. Look for `ledger out of balance`. The recipient still ends at 900, but 299 + 900 + 9 is only 1,208. A free-transfer fixture would miss this entirely. Restore the fee credit.

The three checks mark different places to investigate. A failed `requires` points upstream. The `invariant` checks the intermediate debit exactly where it runs. The `ensures` compares the proposed ledger with the original. All three execute in production. None watches future assignments. In TypeScript the last check would be `if (after !== before) throw new Error("ledger out of balance")`.

## What if the books balance but the customer loses?

Move the fee into the recipient’s balance instead of the fee account. The total still balances. The individual balance assertions catch that misrouting. Keep both kinds of evidence. And commit the balances together in a transaction: two concurrent transfers can each read the same opening balance.

A single example can’t anticipate every split of an amount. Next, [let the runner invent refund requests](/correctness/refunds/).
