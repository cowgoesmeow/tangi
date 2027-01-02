---
title: Choose a project
description: Build the same small applications in Tangi and TypeScript, then run both with one caller.
---

Choose a project and try its success and failure paths. Already have a working app? Try breaking it before a customer does.

## Build for another app

[Build a roster](/tutorials/roster/) that gives each screen the right return type and keeps credentials out of notices. Then [keep a live board current](/tutorials/updates/) when edits arrive faster than you can publish them.

[Dispatch the first available crew](/tutorials/dispatch/) from a browser form. Turn a string into a checked seat count, stop searching when a station can help, and report a failure that a JavaScript caller recognizes.

## Correctness · What did the tests miss?

[Choose a check](/correctness/) or follow one incident from symptom to regression test:

- [Trace a missing cent](/correctness/wallet/) with runtime contracts.
- [Generate partial refunds](/correctness/refunds/) until a discount bug shrinks to a tiny invoice.
- [Replay a duplicate payment webhook](/correctness/webhooks/) after a cancellation.
- [Prove a withdrawal respects escrow](/correctness/escrow/) for every admitted balance.
- [Review an agent’s pricing rewrite](/correctness/refactor/) against a trusted copy.
- [Sell the last seat once](/correctness/reservations/) by combining the checks.

## New in 0.51 · [Choose where failures become values](/tutorials/boundaries/)

**Connect strict input parsing to native JavaScript calls.** Reject a partial number, capture a synchronous throw or promise rejection explicitly, and keep unexpected failures exceptional. Then [edit a delivery](/language/dispatch/) with sparse mutations and before-and-after history.

## 01 · [Validate sensor readings](/tutorials/readings/)

**Build a command-line tool.** Turn a batch of temperature readings into a report. A bad value must stop the calculation and tell the operator which input failed.

- Learn pipes, `Result`, error propagation with `?` and fallible array traversal.
- Compare Tangi's short-circuiting pipeline with an explicit TypeScript loop.
- Try this first if you already write small scripts in JavaScript.

## 02 · [Model a checkout](/tutorials/checkout/)

**Build the decision logic for a UI.** Submit a cart, cancel a payment and confirm a receipt. Reject duplicate submissions and illegal transitions without changing the state.

- Learn tagged types, exhaustive matching and domain boundaries.
- Compare a Tangi match with TypeScript discriminated unions and `never`.
- Try this first if you're deciding which parts of an existing application to move into Tangi.

## 03 · [Build a backend boundary](/tutorials/backend/)

**Connect domain decisions to HTTP.** Build an exhaustive handler, run success and negative consumer tests, then serve it through a small Bun adapter. Learn what belongs in a deployable artifact and how to roll it back.

## 04 · [Migrate with the cookbook](/tutorials/cookbook/)

**Replace one boundary at a time.** Compare an explicitly captured npm call and an async filesystem adapter with TypeScript, preserve rejection behavior, and use the same strict consumer tests before replacing a module.

## 05 · [Migrate one TypeScript boundary](/tutorials/migration/)

**Keep the existing application running.** Exercise parallel implementations with a strict TypeScript caller, distinguish optional fields from required undefined properties, preserve fixed tuples and retain an explicit rollback.

## Before you begin

Follow [Get started](/start/) to install the compiler and Bun. Activate mise so `tangi --version` works from your project directory, or create each tutorial directory under the folder with your `mise.toml` and prefix compiler commands with `mise exec --`. No project requires a framework; the cookbook explicitly installs a pinned npm dependency.
