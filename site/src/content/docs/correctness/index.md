---
title: Which check would catch this?
description: Choose a correctness technique by the failure you need to rule out.
---

Two notifications arrive for one payment. Both have valid types. Both pass validation. The first should trigger a refund and the second should do nothing. A test that sends just one notification will never tell you whether that distinction survives a retry.

## Start with the question

**Did this particular call lose money?** [Follow a transfer across three balances](/correctness/wallet/). A runtime contract stops an actual bad calculation, including one you never thought to test. Untaken branches remain unchecked.

**Which inputs did we miss?** [Generate a stream of partial refunds](/correctness/refunds/). Let Tangi reduce a failing sample to a small receipt you can read. A green run covers the samples it tried.

**Does the order of events matter?** [Replay a late payment](/correctness/webhooks/). Explore every reachable transition in a finite model. This covers arbitrarily long repetitions of those events, provided the state remembers everything that affects the next decision.

**Can any legal amount break the rule?** [Protect funds held in escrow](/correctness/escrow/). Ask a solver for an input that violates the rule. A proof covers the stated domain of the selected calculation, not the database that stores its result.

**Did a rewrite change a price?** [Review an agent’s patch](/correctness/refactor/). Compare two implementations even when both satisfy the same broad guarantee. For a deliberate policy change, review the new rule instead of demanding equivalence.

## Run the incidents locally

Use [Tangi 0.48.0 and Bun](/start/). Give each lesson its own empty directory. Copy the named files, run the passing version, then make the suggested edit. A failure is the point: keep the revealing input and undo the edit. The proof lessons also need [Z3](https://github.com/Z3Prover/z3/releases) on your path. Check with `z3 -version`. The browser playground doesn’t run these commands.

Finish with [a reservation desk with one seat left](/correctness/reservations/). You’ll see why proving a counter never goes negative can still leave you with two tickets for the same seat.
