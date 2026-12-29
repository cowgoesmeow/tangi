# Application adoption evidence

Compare the migration against the 0.35 checkout and confirmation examples. These source counts describe the code, not runtime performance.

## Concrete scenarios

### Checkout: validation and terminal transitions

The store checkout keeps `collect`: invalid email, phone and stock should be reported together, whereas an empty cart should stop before validation. Replacing it with ordinary sequential `?` would silently change that policy. The email predicate and numeric phone-length match became `if` expressions. The empty-cart boolean match remains. Stock validation now uses `Array.find`, not `Array.filter`: only the first unavailable product is required, so constructing an array of every unavailable product is unnecessary. The first-match ordering remains the cart order. This does not claim stock is reserved or a payment is processed.

The tutorial reducer collapses the terminal `Paid` action match into one state arm. All actions, including future ones, are intentionally rejected in that state; `Cart` and `Paying` remain exhaustive action matches. Its API, rejection messages and demonstration output are unchanged. This policy is documented rather than hiding new states behind a wildcard.

Record shorthand is already used for unchanged `state`, `email` and `phone`. `ShippingInfo { email, phone, ..shipping }` already expresses normalization while preserving name and address. Named pattern bindings already express `Network(Timeout { ms })`, `BadResponse { status, body }` and the product ID wrappers in the store model. No record-update or pattern-binding syntax is missing in these scenarios.

### Confirmation: ordered effects and precise absence

The eight-line `examples/hono-api/src/confirm.tg` is retained unchanged: its `Promise.await` plus `Option.toResult(...)?` already expresses the needed dependency ordering. A missing account skips saving; a missing saved receipt becomes `Err("expired")`; account ID zero and an empty receipt remain present. A rejected dependency remains a rejection, not an absence or a domain `Err`.

The deterministic consumer fixture gates lookup with an explicitly resolved promise. It checks the trace before releasing that gate, then checks the exact trace and result. Separate cases cover missing account, missing receipt, lookup rejection and save rejection. No sleep, network, clock or database is involved.

### Readings: generic traversal and domain-specific reporting

`examples/readings` is a runnable CLI with the same temperature contract as the tutorial. `parseBatch<T>` factors nonempty-input validation and first-error traversal out of the temperature report. The callback owns domain parsing; no intermediate array of Results, unchecked cast, default value or skipped failure is needed. The same exported generic function is exercised with structured station records, not just another numeric identity callback. The first-error trace proves later station callbacks are not invoked.

Both Tangi and handwritten TypeScript tutorial implementations use the generic helper. The public CLI output is unchanged. The example uses `process.argv` so either Bun or a compatible Node TypeScript runner can supply arguments; package commands use Bun for the entry point and Node's test runner for deterministic consumers.

## Measured comparison

Counts below are source counts, including blank lines; they do not measure generated JS, compressed bytes, allocations at runtime or latency.

| Surface | Before | After | Disposition |
| --- | ---: | ---: | --- |
| Store checkout source lines | 77 | 110 | Formatted output includes two behavioral assertions and a concrete out-of-stock product fixture; code size is not the optimization target. |
| Store contact validation matches | 2 | 0 | One predicate and one numeric length test now use `if`. |
| Store stock full-result array constructions | 1 | 0 | `Array.find` returns only the first match. |
| Tutorial terminal `Paid` action arms | 3 | 0 | One direct state result replaces the nested match; nonterminal action coverage remains. |
| Confirmation source lines | 8 | 8 | No source rewrite justified. |
| New generic readings source lines | absent | 39 | One reusable generic traversal plus temperature parsing/reporting. |
| New deterministic consumer tests | 0 | 7 | Three confirmation tests, two readings tests and a CLI matrix on Bun and Node. |
| Store placeholder assertions | 2 | 0 | Empty-cart error and ordered contact-error accumulation now assert actual values. |

For the paired tutorial functions below, count physical lines from the declaration through its closing brace (including internal blank lines). Depth counts nested control decisions, including loops and conditional expressions but excluding callbacks. Local annotations count explicit local variable types, not public signatures.

| Tutorial scope | Lines Tangi / TS | Peak depth Tangi / TS | Local annotations Tangi / TS | Casts Tangi / TS |
| --- | --- | --- | --- | --- |
| Checkout `transition` | 19 / 42 | 3 / 3 | 0 / 0 | 0 / 0 |
| Readings `parseBatch` through `report` | 26 / 31 | 1 / 2 | 0 / 1 | 0 / 0 |

Checkout uses one TypeScript-only exhaustiveness helper (`unreachable`); neither pair needs a representation conversion helper. The typed empty array in TypeScript is useful, not redundant. Running the handwritten TypeScript directly with Bun takes no generation step; the Tangi consumer needs one `tangi build` before running. The readings test script runs that step for both runtimes.

## Syntax decisions after scenario evaluation

| Candidate | Checkout evidence | Confirmation/readings evidence | Decision |
| --- | --- | --- | --- |
| Derive traits | Receipt labels and error messages contain domain-specific wording; a mechanical display would not implement that policy. | Report formatting fixes units, precision and threshold wording; confirmation needs no display trait. | No derive feature requested by either scenario. Keep explicit formatting; do not infer a compiler requirement from boilerplate alone. |
| Early returns | Empty-cart `match` isolates validation; `collect` deliberately accumulates instead of returning early. | `?` returns the first parsing/absence error before later work. | No explicit-return syntax needed for these flows. |
| Record shorthand and updates | Unchanged state shorthand; normalized shipping update preserves untouched fields. | Station record payloads survive generic traversal without reconstruction. | Use existing syntax; no new form proposed. |
| Async Result propagation | Checkout validation is synchronous; introducing async would add no domain value. | Await then `?` preserves dependency order, absence and rejection separately. | Existing syntax sufficient; do not combine rejected promises with domain errors implicitly. |
| Pattern bindings | Nested named error fields and product wrapper payloads are already bound directly. | `Ok(number)`/`Err(_)` and report result patterns bind only the values needed. | Existing syntax sufficient; no additional binding notation proposed. |

## 0.37 library admission decisions

| Idiom | Application evidence | Decision |
|---|---|---|
| Rust: lazy fallback, short-circuiting traversal | Readings stops at the first invalid station. Store checkout reports independent invalid fields together. | Keep `unwrapOrElse`, `mapResult` and `collect` distinct. Do not copy nested boxed Option semantics into an erased representation. |
| Lisette: adapters at foreign boundaries | Wavelength confirmation normalizes a nullable ID, email and active flag after an asynchronous lookup. The simpler Hono confirmation uses undefined alone. | Keep explicit `fromNullable` at the adapter. A global null conversion would lose present values. |
| Gleam: data-first named transformations | The playground checkout uses find for the first bad count and reduce for bag and price totals. Store checkout also stops at the first missing product. | The shared operation is already `Array.find`. Keep the two pricing policies in their applications. |
| TypeScript: structural callers and native collections | The playground passes typed catalog data across the package boundary; the confirmation consumer injects asynchronous host callbacks. | Test strict callers and actual runtime values independently. Inference cannot validate input JSON or turn a rejected promise into a typed failure. |

No new general-purpose operation met the two-application threshold. Signature corrections and invalid code generation qualify independently of usage counts.
