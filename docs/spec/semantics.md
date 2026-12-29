# Tangi stabilization contract · ABI 1

This is the target for the supported subset, **not** a claim that the current compiler implements it. [ADR-001](../../experiments/tsrs-interop/results/ADR-001.md) assigns native semantics to Tangi and foreign type queries to TSRS. The public interface is the checked Tangi export surface, not an inference from generated bodies. A rejected source produces a diagnostic on the offending Tangi span and publishes no replacement artifacts.

## Source inventory and limits

Keep the [existing syntax](../llms.txt). The initial scope is `let`, `async fn`, typed parameters, closures, recursion, explicit type parameters, `type`, `type`, `opaque type`, records and updates, arrays, tuples, primitive operators, ADTs, `match` with guards, pipes and `_`, `?`, `await`, `parse<T>`, imports and exports. Keep bare and qualified variants, positional and named arguments, and structural aliases. No new syntax or implicit casts.

- Syntax nesting has a budget of 48 levels. Operators, calls and member chains count toward depth; sibling elements do not accumulate. Template interpolation also has a 48-level lexer limit. On overflow the compiler reports `syntax nesting limit exceeded` and the editor keeps the source but omits the unsafe tree until the next edit.
- Resolve the closest lexical binding **before** its use. A shadowing initializer sees the previous binding. Bindings, variants and methods are identified by canonical module and declaration, not text. Aliasing and reexport preserve identity. Distinct `type` declarations remain distinct across modules even with identical fields. `type` is transparent; opaque representation is accessible only through the defining module's API. TS structural compatibility is not evidence of Tangi identity.
- Instantiate each generic call independently. Unify supplied arguments and expected result, contextualize closure parameters, check every argument including pipe arguments. Require annotations for unresolved recursion or unconstrained parameters. Never infer `any`. Structural subtyping does not turn a raw record into a nominal record. An invalid argument or result is E001.
- `for` methods and `trait` / `impl` syntax exist. Only a uniquely resolved, applicable implementation may dispatch. Resolve the receiver first, then bounds and imports. Reject competing bare methods rather than depending on registration order. Generic trait dispatch, overlapping implementations, advanced TS utility/conditional types without resolved projections, recursive aliases, JSX, macros and arbitrary host objects are outside the initial guarantee. Do not silently fall back to another overload, a JS property or an unchecked type. Existing experimental syntax is not removed.

## Runtime and public TS surface

The inventory follows [type layout](../../crates/tangi-core/src/type_layout.rs), [TS types](../../crates/tangi-core/src/codegen/typescript/types.rs) and [the documented Settable contract](../site/src/content/docs/docs/guide/types.md). Keep these representations; do not generate implicit throwing adapters or a second set of constructor tags.

| Tangi | Public shape and observations |
|---|---|
| `number`, `boolean`, `string`, `()` | JS primitives; unit evaluates to `undefined`, function return `void`. Arrays are JS arrays, tuples fixed-length ordered arrays. |
| Record, structural alias, opaque | Plain object with source field names, structural expansion, or underlying representation respectively. No runtime brand for a record. |
| ADT / tagged newtype | `{ __tag: 'Name' }` plus `value` for one positional payload, `_0`, `_1`, … for multiple, or the declared field names. A plain `tag` is user data. Resolve builtin versus user `Ok`, `None`, etc. by identity. |
| `Option<T>` | `T \| null \| undefined` at the TS boundary. `Some(x)` is `x`; canonical `None` is `undefined`. Both nullish inputs match `None`, never zero, false or empty string. |
| `Settable<T>` | Partial-update field `key?: T \| null`. `Unchanged` omits the own key, `Clear` writes `null`, `Value(x)` writes the payload, including falsy values. Do not rely on JSON serialization to omit `undefined`. |
| `Result<T,E>` | `{ ok: true; value: T } \| { ok: false; error: E }`. Retain both layers of nested Results. |
| Functions and promises | Checked parameter order and generics, optional public return annotation; `async fn ...: T` exposes `Promise<T>`. No implicit unwrapping for TS callers. |

**ABI 1 decision:** keep erased Option. Reject `Option<Option<T>>`, `Option<()>`, `Option<Settable<T>>` and any payload that can itself be absent, including through aliases. Apply the same non-nullish payload requirement to `Value`. Check generic instantiations; reject an unprovable public representation. Use an explicit tagged ADT for additional states. This restricts ambiguous programs without changing the wire format.

When importing TS, a required nullable or undefined union becomes Option. For outbound `None`, pass `null` to a null-only slot, `undefined` where allowed, omit an absent trailing optional argument or property. Never shift positional arguments across a hole. Both nullish values of an ordinary Option are the same state. Optional **and** nullable PATCH fields use Settable: missing or `undefined` means unchanged, `null` means clear. Reject APIs requiring a fourth distinct present-undefined state without an explicit adapter.

## Evaluation and errors

Evaluate receiver/callee and supplied arguments exactly once in source order. Evaluate the pipe input before stage arguments. Move already computed values into parameter order for labels and holes. A partial application captures supplied expressions once when created; only the holes are filled later. Record updates do not mutate the source. `&&` and `||` short-circuit. Match evaluates the subject once, tries arms in source order and evaluates a guard only after the pattern matches. Guards cannot establish total coverage; missing cases are E004. `?` returns the first `Err` or `None` from the enclosing compatible function, otherwise yields its payload. No later effect runs. Reject incompatible use (E005).

Package imports are untrusted unless marked `trusted` on the import or binding. Project-local modules follow their declared contracts. Trust changes exception conversion, never argument checking, validation or mutability. Resolve the call's effect once, including aliased imports.

| Declared foreign result | Untrusted result | Trusted result |
|---|---|---|
| `T` | `Ok(value)` or `Err(error)` | `T`; throw propagates |
| `Promise<T>` | `Promise<Result<T, Error>>`; immediate throw and rejection both fulfill with `Err` | `Promise<T>`; no catch |

Catch only invocation and settlement, not argument evaluation, subsequent code or an enclosing pipeline. Preserve an `Error` instance by identity. Normalize any other thrown value to `new Error('Foreign call failed', { cause: thrown })`; the cause, not the message, is contractual. Wrap exactly once per untrusted call, even if `T` itself is a Result. Never return `Result<Promise<T>, Error>` for a declared async call. Apply nullable conversion to the successful payload, not the error. No retries.

## Numbers, equality and ownership

Use JS binary64 arithmetic, including fractional division, infinities, signed zero, NaN and rounding. No Rust integer division or implicit boolean/string coercion. `==` and `!=` require the same static type (E008). Compare primitive values with JS strict equality: NaN differs from itself; signed zeros compare equal. Compare dense arrays and tuples in order and records by own fields independent of key order, recursively, including variant tags and payloads. Treat both Option absences alike; distinguish omitted and cleared Settable fields. Reference identity is not structural equality. Functions, cyclic data, foreign identity objects and unvalidated unknown values have no supported structural comparison; require an explicit comparison or validated acyclic projection. Do not recurse indefinitely.

`const` bindings and reachable Tangi data are immutable through Tangi operations (including array mutators, E021). Function-local `let` bindings may be reassigned with `name = expression`; this does not permit mutation of parameters, record fields or array elements. This is not a deep freeze of JS objects. Foreign aliases retain foreign ownership. Validate and copy mutable inputs before treating them as owned immutable data, or require an explicit ownership adapter. Do not accept mutable covariance, `readonly` aliases, non-null assertions or TS casts as proof. Map imported `any` to `unknown`; narrow or validate before use. An unsupported projection is an error, not permission to emit unchecked code.

## Validation

`parse<T>(raw)` evaluates `raw` once and returns `Result<T, Error>`. Never coerce. Resolve aliases and opaque bases, check primitive kinds, literal membership including `OneOf`, each array element, tuple arity and positions, and each required own field of structural **and nominal** records, recursively. Extra data fields are allowed. Validate present optional fields, treating absent Option fields as `None`. Reject null/non-record containers, invalid nested values and cycles in traversed data with `Err`, not stack overflow. Shared acyclic subtrees are not cycles. `parse<unknown>` gives no new guarantee. Validation is not a transfer of ownership.

Reject targets without a finite supported validator at the type argument (E058): unresolved type parameters, recursive schemas, function signatures, promises, foreign class instances, maps/sets and unions without a supported discriminator. No `typeof function` or object-only proof. For this subset use explicit decoders for tagged sums and Result input rather than guessing a payload from an object check.

## Modules and migration

File builds use one checked Oxc TypeScript/TSX target by default; explicit `--backend oxc` is accepted and there is no legacy target or silent fallback. Native Tangi checking defines the public exports. Embedded TSRS checks generated bodies and emits authoritative declarations, rather than Oxc isolated declarations. Plugins use the same checked target through module JSON without publishing declaration files; build and watch publish declarations through embedded TSRS. Bundler output carries inline expression mappings to Tangi source, and deployment JavaScript maps compose those mappings.

Keep relative source identity and folder structure: `src/domain/types.tg` maps to `.tangi/src/domain/types.ts` (or `.tsx` when the output contains JSX) and `.tangi/src/domain/types.d.tg.ts`. Keep `.tg` source imports and extensionless local imports in bundler mode. A `.d.tg.ts` is type information only. Never resolve a deleted source through old output. The deployment target is ESM `src/domain/types.js` plus matching `src/domain/types.d.ts` under the output root; runtime relative imports name the emitted `.js`, package specifiers retain their public export paths. Use the same checked symbols for implementation and declarations. Reject ambiguous paths, missing exports, incompatible type/runtime resolution and paths escaping the output root. CommonJS and Yarn PnP are not deployment targets. Task 09 owns deployment emission; the disposable Node16 test harness is not that emitter.

Pin the compiler and dependencies, rebuild producers and consumers together, and run strict TS plus runtime fixtures before migrating. Replace ambiguous Options with named variants, handle newly detected invalid input, replace unchecked validators with decoders, and handle untrusted Results explicitly. Do not mark an import trusted just to restore an old return type. Tag, payload, module-path or promise-shape changes require a reviewed migration ADR and ABI revision, not silent regeneration. Roll back by restoring the prior pinned toolchain and rebuilding from clean sources.

## Executable evidence

The full gate runs the portable suite in Bun, Node, Chromium and a dedicated worker. Set `TANGI_PLAYWRIGHT_PROJECT` to the absolute path of a project with Playwright, Chromium and the Node and Bun types installed. For a disposable project:

```sh
export TANGI_PLAYWRIGHT_PROJECT="$(mktemp -d)"
(
  cd "$TANGI_PLAYWRIGHT_PROJECT" || exit 1
  echo '{"private":true}' > package.json
  bun add --dev @playwright/test @types/node @types/bun
  PLAYWRIGHT_SKIP_BROWSER_GC=1 bunx playwright install chromium --only-shell
)
```

Run `bun install --frozen-lockfile` and `bun run verify`. The [CLI contracts](../../crates/tangi-cli/tests/build_interop.rs) use temporary projects, strict official TypeScript and Node. [Values](../../crates/tangi-cli/tests/build_interop/values.rs), [effects](../../crates/tangi-cli/tests/build_interop/effects.rs) and [semantics](../../crates/tangi-cli/tests/build_interop/semantics.rs) enforce the contract on every run. [E4](../../experiments/tsrs-interop/src/corpus.rs) pairs inference, shadowing, partial application, trait ambiguity, nullable calls and pattern cases. [E3](../../experiments/tsrs-interop/fixtures/foreign/probe.ts) demonstrates TS escape hatches, not permission to use them.

Run just the interop contracts with `cargo nextest run --locked --cargo-profile ci -p tangi --test build_interop`. A mismatch fails the gate. The [strict generated-body check](../../scripts/typecheck-emitted.sh) also requires zero TypeScript diagnostics in all three examples.
