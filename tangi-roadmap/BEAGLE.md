# Beagle review · 0.53.0 design boundary

[Execution order and external acceptance](TASKS.md) · [Roadmap](README.md) · [Previous decisions](https://github.com/cowgoesmeow/tangi/blob/v0.52.0/tangi-roadmap/BEAGLE.md)

**Frozen design, not shipped behavior.** The fresh 0.52 port preserved the public shapes with workarounds. The goal now is to delete the workarounds without losing what they protected. Each numbered section corresponds to a finding from that port. Examples describe the target language.

## Simplification review

| Pressure | Use one mechanism | Avoid |
|---|---|---|
| Class constructors, generic callbacks, overloads, optional calls | One checked call contract: parameter positions, external names, omission, receiver, generic substitutions, result and source identity. Project it into signatures, diagnostics and declarations. | Inferring public APIs from emitted code, per-feature argument reordering or a second dispatch language. |
| Native records and foreign libraries | Tangi owns native identity and absence. TSRS owns foreign operations, even midway through a chain. Cache the reference and result, not a reconstruction of the library. | A parallel TypeScript type system or special cases named after packages. |
| Match, conditionals, overloads and spread | Reuse branch facts about reachable alternatives. Invalidate affected facts on assignment or possibly invalidating mutation. | Type-level match, generated structural predicates, assertions that manufacture evidence. |
| Async code, schema literals, receiver calls and loops | Preserve evaluation order, context, suspension and source mapping in typed lowering before Oxc printing. | Post-processing text, synthetic async wrappers, blanket casts or blanket freezing. |
| Check, build, watch and LSP | Reuse revision-aware semantic and generated validation results. Compare warm results with fresh output. | A second full build per check, stale editor answers, or a correctness check users must opt into. |

**Breaking changes are deliberate.** Replace 0.52 `#[overload]` arm inference with written signatures. Migrate its examples, fixtures, declarations, fixes and editor support together. An explicit constructor defines its JS arguments; an ordinary record does not change construction style. Reject ambiguous nested options instead of silently flattening them. Provide before/after guidance, not a new migration command or permanent alternative syntax.

**Complexity limits.** Share work across overloads, but never substitute a check against the broad union for verifying each contract. Preserve correlations without expanding unrelated unions. Keep cache keys sensitive to substitution, compilation target, resolution environment and dependency revisions; bound retention across edits. Diagnose an unprovable contract at its source instead of emitting `any` or changing runtime behavior. Measure before introducing another command, mode or abstraction.

## Decisions and acceptance cases

### 01 · Formatting cannot change a program

`private values: Array<number> = []` must never become a field named `private`. Compare normalized parsed/lowered structure before writing changed output. Ignore spans, trivia and generated IDs, not identifiers, visibility, attributes, initializers or significant grouping. Preserve comments and directives separately. Reuse the initial parse, skip unchanged output and reject new parse failures. CLI and LSP must leave the original intact with a useful diagnostic on disagreement. Require idempotence and property-based round trips for syntax combinations, including every new construct below.

### 02 · Constructor parameters are not fields

```tangi
#[class(Error)]
export struct ServiceError {
    readonly code: string
    details: Option<string>
}

impl ServiceError {
    fn constructor(self.code, message: string, self.details = None, options: Option<ErrorOptions> = None) {
        super(message, options)
        self.name = "ServiceError"
    }
}
```

`message` and `options` are ordinary parameters, not storage. `self.code` binds a declared field, infers its type and initializes it after `super` and before subsequent user statements. Check defaults, readonly initialization and definite assignment on every successful path. Require exactly one valid `super` before using `self` in derived constructors. Test branching, early failure, unknown and duplicate bindings, missing initialization and pre-super access. Never panic on an invalid mapping. No automatic error naming.

### 03 · Preserve the JavaScript constructor

An explicit constructor gives positional JS and declaration signatures. Named Tangi calls preserve source evaluation order and use `undefined` for necessary interior gaps, not gratuitous trailing arguments. Derive imports from actual type and runtime uses, including thrown classes and base constructors. Verify `new ServiceError("E_IO", "read failed")`, `instanceof`, cause, private defaults per instance and declaration consumers through re-exports.

Keep field-based construction for ordinary structs and plain classes without explicit constructors. A derived class without new required fields or an explicit constructor inherits its base call contract, including foreign overloads via TSRS; otherwise require an explicit constructor. No positional attribute, separate primary constructor or factory wrapper.

### 04 · A successful check covers generated code

Preserve contextual literals through temporaries, callbacks and branches. Add a precise annotation or `satisfies` only when needed. Mutable by default; `readonly` literals retain exact keys, tuple positions and values. `Map.empty<K, V>()` and `Set.empty<T>()` also take type arguments from context. Avoid accidental `never` and unnecessary empty arrays.

Validate emitted TypeScript bodies and public declarations in memory during `tangi check`, including affected dependents. Reuse results in build; update LSP in the background without publishing stale diagnostics. Recheck local bodies after private edits; invalidate callers when a dependency they consume changes, including inlined or reflected facts. Test malformed output, recovery and strict downstream calls without relying on `@ts-nocheck`. Map failures to source, distinguish compiler defects from foreign contract errors and expose both to agents. No `--fast` escape hatch without measurements.

### 05 · Foreign types stay foreign

Preserve foreign brands, conditional and mapped types, predicates, overloads, generic inference, constraints and intersections under TSRS. Ask it about the connected operation, including computed literal and symbol access, contextual callbacks, `#[satisfies]` and intermediate builder results. Do not demand spurious `Object` members or eagerly visit unrelated schema fields. Test accepted and rejected Effect, Zod, ArkType and Kysely calls; completion mid-chain, upstream contract drift and bounded cache retention matter as much as the final result.

```tangi
const result = StandardSchema.validate(schema, raw) |> await
```

Use `StandardSchema.Input<typeof schema>` and `StandardSchema.Output<typeof schema>`. Normalize sync and async validation to an awaited `Result` preserving issue paths. A successful thenable payload stays inside the success case, not implicitly awaited. Exercise distinct input/output types and an explicit decoder-side codec adapter. No inferred inverse for transforms.

### 06 · Static tools see the literal

A schema that works at runtime but falls back during bundling is a regression. Emit direct object and array literals when written as such; no helper, spread rewrite or IIFE that hides them from a static consumer. `readonly` is compile-time only. `Object.freeze` is explicit and shallow. Test emitted Oxc shapes, real ArkType precompilation with zero fallbacks and equivalent runtime output in both optimization modes. Include the emission decision in `--explain-optimizations`. No `#[static]`.

### 07 · Generic calls, defaults and arity

```tangi
trait Repository {
    fn transaction<T>(self, op: (Transaction) -> Promise<T>): Promise<T>;
    fn recent(self, limit: Option<number> = None): Promise<Array<User>>;
}
```

Support method and function generics, constraints including intersections and foreign types, defaults such as `<T: HasId = User>`, and explicit polymorphic callable fields such as `<T>((Transaction) -> Promise<T>) -> Promise<T>`. The caller chooses `T` on each invocation. Keep names for named calls, not structural identity. Preserve tuple rest forwarding, for example `fn admit<Args: Array<unknown>, T>(operation: (...Args) -> Promise<T>): (...Args) -> Promise<T>`. No unrestricted higher-rank inference.

| Parameter | Omit? | Meaning |
|---|---|---|
| `limit: Option<number>` | No | The caller passes a value or `None`. |
| `limit: Option<number> = None` | Yes | Omission means absence. |
| `limit: number = 25` | Yes | The implementation supplies the default. |
| `limit: number \| null` | No | `null` is a value, not absence. |

A contract with an omittable argument can use a concrete implementation default when every legal call remains compatible. Respect foreign optionality. Test omission, explicit `undefined` from JS, null, reordered named calls and observable argument count. No `= _` syntax.

### 08 · Aliases, intersections and one absence representation

Resolve transparent aliases lazily with cycle detection and shared canonical identity. Keep readable alias names, brands, opacity and readonly distinctions. Independent symbol identities survive import aliases and re-exports without duplicate TS declarations. Combine compatible native requirements; diagnose contradictory required fields. Use `Override` for deliberate replacement. Hand foreign intersections to TSRS.

`Option<P | null>` distinguishes `None` (omitted), `Some(null)` (present clear) and `Some(value)` (present update) when `P` excludes `undefined`. Keep domain mutation intent in `Mutation` and `FieldMutation`. Carry representability constraints through generic construction and instantiation: reject `Option<Option<T>>` and aliases or substitutions that admit indistinguishable `Some(undefined)`. No implicit boxing or flattening. Test generic vice-slot data through check, declaration and execution.

### 09 · Promise ownership and optional calls

Native `.then`, `.catch` and `.finally` operate on a promise without an intervening await or E026. Use TSRS for `Promise.all` with tuples and dynamic arrays, `allSettled`, `any`, `race`, `resolve` and `reject`. `Promise.props({ user: fetchUser(), roles: fetchRoles() })` joins a statically named record through one tuple join. Preserve start order and result names; elide reconstruction only when unobservable. It does not bound concurrency.

Use `Promise.detach` with an explicit rejection handler; report handler failures through the host. `Promise.ignore` deliberately suppresses rejection. Warn by default on floating promises and async-as-void callbacks. Suggest ownership choices without automatically inserting `await` or `async`.

Support `?.()`, optional member access and native `.call`, `.apply`, `.bind`. Evaluate the receiver once, preserve `this`, skip argument side effects on absent calls and keep one short-circuit absence layer. Do not auto-bind extracted methods. Distinguish an absent receiver from a missing method.

### 10 · Preserve observable suspension

A direct promise return preserves identity; an async function has its own promise. Never turn a synchronous throw into rejection, or add a microtask via a synthetic async IIFE. Lower branches and early exits in the owning frame. Compare traces for direct return, explicit await, rejected calls, `try`/`finally`, stale timers, refresh replacement and shutdown using deterministic scheduling. Keep application concurrency policy out of the standard library.

### 11 · Ordinary JavaScript data and control flow

Add `while`, `loop`, `break` and `continue`; only `loop` accepts `break expr`. Check exit type joins and nearest-loop control flow. No labels or `do while`. Distinguish `{}` as empty record data from `()` as unit and TS `{}` as non-nullish. Express an empty string-keyed payload with `Record<string, never>`.

Resolve Tangi operations first, then delegate JS-backed arrays, maps, dates and strings to TSRS, respecting readonly and target availability. Cover negative `.slice`, `Object.hasOwn`, `Object.entries`/`fromEntries`, `Reflect.ownKeys`/`get` and `Array.isArray`. Add `Object.isPlainObject` with tests for null prototypes, arrays and class instances. Preserve sparse JS behavior; derived array codecs check density. No polyfills, `Array.isDense` or generated structural `Type.is`. Runtime `is` needs real evidence, such as a primitive, class or `Array<unknown>`, not an element-type assertion.

```tangi
#[satisfies(ReadonlyArray<PathDefinition>)]
export const paths = readonly [
    { name: "home", path: "/" },
    { name: "settings", path: "/settings" },
]
```

Check catalog shape without widening its literals. Support `T["field"]`, `Settings[K]`, `Type.Key<T>`, `Type.Value<T>`, `Type.Element<T>` and deterministic `Type.keys<T>()` / `Type.values<T>()` for finite supported types. Test exact tuple results and invalid keys in both languages. No general compile-time evaluator or new expression-level `satisfies`.

### 12 · Structural dispatch, spreads and overloads

Match required properties in source order using patterns such as `{ members }` and `{ subteams }`. Distinguish inherited membership (`in`) from own presence (`Object.hasOwn`). Do not infer exclusion merely because an open structural type does not declare a field. Check overlapping and optional shapes conservatively for reachability and exhaustiveness. Prefer explicit discriminants when the producer controls the model. Use `Option<FlatTeam>` projections or imported TS predicates rather than a new predicate language.

Distribute record spreads over union alternatives without mixing their fields. Preserve JS own enumerable keys, including symbols, getter order, presence and overwrite order. Do not promise prototype preservation or generic `T -> T` for a spread that loses refinements. Test the dual/three-team roster distinction with extra fields and ambiguous input. Use a separate function where a stronger promise cannot be established.

#### Overload declarations

```tangi
export fn read(path: string): Promise<Uint8Array>;
export fn read(path: string, encoding: "utf8"): Promise<string>;
export fn read(path: string, encoding: "json"): Promise<JsonValue>;

export async fn read(path, encoding) {
    match encoding {
        None -> readBytes(path) |> await,
        Some("utf8") -> readText(path) |> await,
        Some("json") -> readJson(path) |> await,
    }
}
```

1. Adjacent semicolon signatures, consistent explicit visibility and exactly one body, except declaration-only contracts such as traits. Apply to functions, methods, constructors and generic signatures. Infer body parameters, omission and result constraints from the written contracts; allow compatible explicit annotations. Declare generic binders explicitly when referenced in the body. Public return lint and fixes must respect the written set.
2. Only public signatures participate in calls. Resolve by legal arity, argument names, constraints and types in declaration order. Diagnose duplicate, shadowed, ambiguous and incompatible overlapping signatures. Named arguments lower to positions; erased brands and parameter names are not runtime discriminants.
3. Keep the surviving argument tuples together. Recommend `match` on a discriminant; equivalent ordinary control flow works. For `send("email", address, subject, body)` versus `send("sms", phone, body)`, narrowing the channel also narrows destination and required slots. Check every reachable return against each applicable signature, including promised results. A `string -> number` / `number -> string` implementation returning its input must fail. Emit one body with only developer-written dispatch.
4. Distribute finite unions when every possible call is covered. Expose a safe union fallback to TS callers where representable without widening the accepted calls. A union of valid argument tuples is not a tuple of independent unions. Reject the latter if any combination fails. Never publish the implementation signature as a shortcut. Keep foreign resolution with TSRS.
5. Filter completion and signature help as arguments arrive. Hover shows the selected contract; navigation reaches the declaration and body. Distinguish references by selected signature. Include candidates, substitutions and rejection reasons in structured diagnostics. Test invalid prefixes, named calls and dynamic arguments as well as successful calls.

Use indexed maps for simple key-to-result relationships and defaults for genuinely optional values. No `#[preserve_variant]`, `#[returns]`, function clauses, hidden runtime tags or inferred public overloads from arbitrary bodies.
