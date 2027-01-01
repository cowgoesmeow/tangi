# Tangi 0.51 semantic contract

This reference describes the experimental public language surface. [ADR-001](../../experiments/tsrs-interop/results/ADR-001.md) assigns native semantics to Tangi and foreign type queries to TSRS. The public interface is the checked Tangi export surface, not an inference from generated bodies. A rejected source produces a diagnostic on the offending Tangi span and publishes no replacement artifacts.

## Source inventory and limits

See the [syntax reference](../llms.txt) for `const`, function-local `let`, `async fn`, closures, generics, `type`, `struct`, `enum`, brands, records, arrays, tuples, unions, `never`, `match`, pipes, `?`, `.await?`, `throw`, `try`/`catch`/`finally`, `parse<T>`, imports and exports. TypeScript casts are not a substitute for checking or validation.

- Syntax nesting has a budget of 48 levels. Operators, calls and member chains count toward depth; sibling elements do not accumulate. Template interpolation also has a 48-level lexer limit. On overflow the compiler reports `syntax nesting limit exceeded` and the editor keeps the source but omits the unsafe tree until the next edit.
- Resolve the closest lexical binding before its use. A shadowing initializer sees the previous binding. Bindings, variants and methods are identified by canonical module and declaration, not text. Aliasing and re-export preserve identity. Distinct nominal struct, enum and brand declarations retain identity across modules; structural type aliases are transparent. Opaque representation is accessible only through the defining module's API.
- Instantiate each generic call independently. Unify supplied arguments and expected result, contextualize closure parameters, check every argument including pipe arguments. Require annotations for unresolved recursion or unconstrained parameters. Never infer `any`. Structural subtyping does not turn a raw record into a nominal record. An invalid argument or result is E001.
- `for` methods and `trait` / `impl` syntax exist. Only a uniquely resolved, applicable implementation may dispatch. Resolve the receiver first, then bounds and imports. Reject competing bare methods rather than depending on registration order. Generic trait dispatch, overlapping implementations, advanced TS utility/conditional types without resolved projections, recursive aliases, JSX, macros and arbitrary host objects are outside the initial guarantee. Do not silently fall back to another overload, a JS property or an unchecked type. Existing experimental syntax is not removed.

## Runtime and public TS surface

The inventory follows [type layout](../../crates/tangi-core/src/type_layout.rs), [TS types](../../crates/tangi-core/src/codegen/typescript/types.rs) and the [types reference](../site/src/content/docs/docs/reference/types.md). Do not generate implicit throwing adapters or a second set of constructor tags.

| Tangi | Public shape and observations |
|---|---|
| `number`, `boolean`, `string`, `()` | JS primitives; unit evaluates to `undefined`, function return `void`. Arrays are JS arrays, tuples fixed-length ordered arrays. |
| Record, structural alias, opaque | Plain object with source field names, structural expansion, or underlying representation respectively. No runtime brand for a record. |
| ADT / tagged newtype | `{ __tag: 'Name' }` plus `value` for one positional payload, `_0`, `_1`, … for multiple, or the declared field names. A plain `tag` is user data. Resolve builtin versus user `Ok`, `None`, etc. by identity. |
| `Option<T>` | `T \| undefined` at the TS boundary. `Some(x)` is `x`; None is undefined. Null is present, including Some(null); falsy values remain present. |
| `Mutation<T>` | Sparse assignments: omission preserves a field, own None clears an optional field, and null assigns a nullable field. Use the mutation codec when serializing explicit clears. |
| `Result<T,E>` | `{ ok: true; value: T } \| { ok: false; error: E }`. Retain both layers of nested Results. |
| Functions and promises | Checked parameter order and generics, optional public return annotation; `async fn ...: T` exposes `Promise<T>`. No implicit unwrapping for TS callers. |

Option erases to its payload or undefined. Reject payloads that can themselves be absent, including through aliases: for example `Option<Option<T>>` and `Option<()>`. Null is not absence and is allowed in `Option<T | null>`. Use a record or explicit tagged enum to represent additional absence states.

When importing TS, null stays present and undefined becomes Option. Option record fields may be omitted; nullable fields remain required. Preserve positional argument holes when skipping a nonfinal optional argument. Use Mutation<T> for sparse patch intent.

## Evaluation and errors

Evaluate receiver/callee and supplied arguments exactly once in source order. Evaluate the pipe input before stage arguments. Move already computed values into parameter order for labels and holes. A partial application captures supplied expressions once when created; only the holes are filled later. Record updates do not mutate the source. `&&` and `||` short-circuit. Match evaluates the subject once, tries arms in source order and evaluates a guard only after the pattern matches. Guards cannot establish total coverage; missing cases are E004. `?` returns the first `Err` or `None` from the enclosing compatible function, otherwise yields its payload. No later effect runs. Reject incompatible use (E005).

## Explicit exception boundaries

All calls use native JavaScript behavior, including npm and relative TypeScript
imports. A sync throw escapes; a rejected promise stays rejected. There are no
trusted imports and no implicit Result wrappers. Argument checking still uses
installed TypeScript declarations. `?` propagates an existing Option or Result;
it does not catch exceptions or await promises.

Use a thunk to choose exactly what gets caught:

```tangi
import { parseYaml } from "yaml-lib"

fn decode(text: string) {
  Result.try(() => parseYaml(text), mapErr: Error.fromUnknown)
}
```

Without `mapErr`, `Result.try(() => operation())` returns `Result<T, unknown>`.
With `mapErr: Error.fromUnknown`, it returns `Result<T, Error>`. Only code executed
inside the thunk is caught, including argument expressions placed there. A throw
in the error mapper itself is not a successful recovery.

For a promise-returning thunk, the result is `Promise<Result<T, E>>`; invocation
throws and promise rejections become Err. Await before propagating:

```tangi
import { readFile } from "node:fs/promises"

export async fn loadText(path: string): Result<string, Error> {
  const text = Result.try(() => readFile(path, "utf8"), mapErr: Error.fromUnknown).await?
  Ok(text)
}
```

Do not start the operation before entering the thunk. `Result.try(() => pending)`
cannot catch a throw that already happened while creating `pending`.

Native `throw`, `try`/`catch`/`finally` are also available. A catch value is
`unknown`; normalize it before reading Error properties. A throw has type `never`.
`finally` runs for normal completion and abrupt exits; its value is not the
value of the try expression.

```tangi
fn fail(message: string): never { throw Error(message) }

fn message(): string {
  try { fail("missing") } catch (cause) { Error.fromUnknown(cause).message }
}
```

`Option.orThrow(option, () => Error("missing"))` calls its factory only for None.
`Result.orThrow(result)` throws the original Err value;
`Result.orThrow(result, (cause) => Error.fromUnknown(cause))` maps only Err.
`Some(null)` is present and must not invoke an Option fallback. Normalization
with `Error.fromUnknown` preserves an existing Error's identity; thrown values
need not already be Errors.

## Numbers, equality and ownership

Use JS binary64 arithmetic, including fractional division, infinities, signed zero, NaN and rounding. No Rust integer division or implicit boolean/string coercion. Equality uses JavaScript strict value equality for primitives and identity for objects, arrays and tuples. NaN differs from itself; signed zeros compare equal. Use a derived Eq operation for supported structural comparison instead of assuming `==` traverses fields. Null remains distinct from None.

Records and arrays are mutable by default. `const` prevents binding reassignment, not field or element writes. Readonly literals reject writes but do not freeze objects at runtime. Imported any becomes unknown; validate or narrow before use.

## Validation

`parse<T>(raw)` evaluates `raw` once and returns `Result<T, Error>`. Never coerce. Resolve aliases and opaque bases, check primitive kinds, literal membership including `OneOf`, each array element, tuple arity and positions, and each required own field of structural **and nominal** records, recursively. Extra data fields are allowed. Validate present optional fields, treating absent Option fields as `None`. Reject null/non-record containers, invalid nested values and cycles in traversed data with `Err`, not stack overflow. Shared acyclic subtrees are not cycles. `parse<unknown>` gives no new guarantee. Validation is not a transfer of ownership.

Reject targets without a finite supported validator at the type argument (E058): unresolved type parameters, recursive schemas, function signatures, promises, foreign class instances, maps/sets and unions without a supported discriminator. No `typeof function` or object-only proof. For this subset use explicit decoders for tagged sums and Result input rather than guessing a payload from an object check.

## Modules and migration

File builds use one checked Oxc TypeScript/TSX target by default; explicit `--backend oxc` is accepted and there is no legacy target or silent fallback. Native Tangi checking defines the public exports. Embedded TSRS checks generated bodies and emits authoritative declarations, rather than Oxc isolated declarations. Plugins use the same checked target through module JSON without publishing declaration files; build and watch publish declarations through embedded TSRS. Bundler output carries inline expression mappings to Tangi source, and deployment JavaScript maps compose those mappings.

Keep relative source identity and folder structure: `src/domain/types.tg` maps to `.tangi/src/domain/types.ts` (or `.tsx` when the output contains JSX) and `.tangi/src/domain/types.d.tg.ts`. Keep `.tg` source imports and extensionless local imports in bundler mode. A `.d.tg.ts` is type information only. Never resolve a deleted source through old output. The deployment target is ESM `src/domain/types.js` plus matching `src/domain/types.d.ts` under the output root; runtime relative imports name the emitted `.js`, package specifiers retain their public export paths. Use the same checked symbols for implementation and declarations. Reject ambiguous paths, missing exports, incompatible type/runtime resolution and paths escaping the output root. CommonJS and Yarn PnP are not deployment targets. Task 09 owns deployment emission; the disposable Node16 test harness is not that emitter.

Pin the compiler and dependencies, rebuild producers and consumers together, and run strict TS plus runtime fixtures before migrating. Replace ambiguous Options with named variants, handle newly detected invalid input, replace unchecked validators with decoders, and choose explicit Result.try boundaries. There are no trusted import modifiers. Tag, payload, module-path or promise-shape changes require a reviewed migration ADR and ABI revision, not silent regeneration. Roll back by restoring the prior pinned toolchain and rebuilding from clean sources.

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

## Sparse mutations and change history

`#[derive(Patch)]` generates operations for a struct. Use `Mutation<User>`
(or the generated `User.Mutation`) for input, not a change-history object.

```tangi
#[derive(Patch)]
struct User {
  name: string,
  nickname: Option<string>,
  note: string | null,
}

const saved = User { name: "Grace", note: null }
const mutation: Mutation<User> = { name: "Ada", nickname: None }
const edited = saved.patch(mutation)
const report = saved.patchWithChanges(mutation)
const history = User.diff(saved, edited)
const codec = Codec.derive<Mutation<User>>()
```

Omitted keys leave the original field unchanged. A supplied value assigns it,
including `false`, `0`, and `""`. An own `None` clears an Option field; it is not
an omitted mutation key. Null is an ordinary assignment only for a nullable
field. Clearing a required field or assigning null to a non-nullable field is
an error. A mutation does not rerun construction defaults.

`patchWithChanges` returns `{ value, changes }`. `User.diff(before, after)` is
sparse history: each changed field contains `{ before, after }`. History is not
replayable mutation input. `FieldMutation.fromOption(value, onNone: FieldMutation.clear())`
chooses clearing on absence; use `onNone: FieldMutation.unchanged()` to preserve it.
Choose that policy explicitly rather than accidentally treating None as omission.
Use `Codec.derive<Mutation<User>>()` for mutation serialization: JSON alone
cannot preserve an own undefined clear operation.
