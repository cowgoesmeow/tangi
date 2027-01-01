# Beagle review · 0.52.0 design boundary

[Execution order](TASKS.md) · [Roadmap](README.md)

Accepted direction for planning, not available syntax or a release announcement. These decisions supersede conflicting older proposals for this cycle. Reopen a decision for a concrete counterexample, not to add another convenience spelling. The goal is to remove workarounds while preserving JS behavior and useful diagnostics for both languages.

## Simplification review

| Collision | Resolution and regression to catch |
|---|---|
| `#[satisfies]` inference vs default return lint | Do not insert redundant annotations into fully context-typed methods. Removing an upstream requirement must expose lost inference rather than leave a silently detached signature. Extra members remain legal. |
| `#[overload]` vs return fixes | A union annotation alone loses the input/result relationship. Keep arm types even with an explicit overall bound. Never apply a fix that changes a call's inferred result, contextual typing or public overload set. |
| TypeScript interfaces vs runtime identity | A contract check cannot install methods on a record. If JS expects a callable member, require an actual field or class method. A structural interface is not a catch filter. |
| Exception warnings vs async work | Reuse checked control flow. A catch around returning an unawaited promise does not handle its later rejection. Do not equate handling a rejected promise with inspecting a fulfilled `Err`. |
| Privacy vs serialization | Omitting a field from a type does not remove a runtime property. Test nested records, spread, JSON and historical changes from JS. Redaction never silently changes codecs. |
| Source checking vs deployed declarations | Derive the public contract before optimization. Use it for editor signatures, fixes, declaration emission and semantic invalidation. Do not infer the API again from optimized JS. |
| Stable types vs stale executable code | Track actual codegen dependencies separately. An inlined body edit can require new consumer JS without a new public declaration. A moved origin can require a new map without a type change. |
| Fast editor vs safe publication | Unsaved overlays belong to the editor. Only validated on-disk builds publish artifacts. A declaration-only build must not imply runtime output is fresh. |

## Decisions and acceptance cases

### 01 · Structs, classes and contracts

Keep ordinary structs as records and inherent `impl` methods as standalone functions. `#[class]` supplies JS identity and prototype methods; `#[class(Base)]` supports concrete and abstract bases. Use Tangi construction for Tangi values and `new` for foreign constructors. Check explicit `super(...)` argument mapping against the base constructor, evaluate arguments once and forbid access to `self` before initialization. Verify `instanceof`, native Error ancestry and inherited abstract requirements in JS.

Put `#[satisfies(A, B)]` on the declaration, never an impl block. Check the complete runtime-visible shape even when unused: fields, defaults, inherited members, function-valued fields and methods across blocks. Support functions, constants, types and enums where meaningful. Share compatible requirements, diagnose conflicts and offer missing-member fixes and navigation. Keep field types explicit. Recommend named parameters without redundant type annotations on context-typed methods. Contract checking neither widens the public type nor generates adapters. No new class grammar, named factory protocol or delegation machinery.

### 02 · Exceptions and ownership

Keep native throw, try/catch/finally, explicit `Result.try(() => work())` and existing `orThrow` behavior. Lower selective `catch (error: NotFoundError)` arms in order to one JS catch; rethrow the original unmatched value. Test primitive throws, subclasses, finally ordering and asynchronous rejection. Warn on identifiable unhandled throws or rejections across known call chains, respecting typed filters, explicit result conversion and exported boundaries. Never claim complete foreign throw inference. Allow project, file and local suppression through shared lint policy; no mandatory throws annotations or special lazy syntax.

### 03 · Collections

Use JS mutation and return semantics for native Array, Map and Set operations. Replace immutable `Map.set` and `Set.add` usage with `with`; use `without` for removal. Check readonly receivers. Cover native `getOrInsertComputed` where available, live `for (key, value) in map`, async iteration and explicit snapshots. Demonstrate mutation during iteration. No mutation markers, Entry abstraction or new sparse-array syntax.

### 04 · Platform APIs

Native names retain native behavior: `Date.now()` returns milliseconds; `new Date()` produces an object. Recommend Temporal for civil dates and time zones, with explicit target availability and no injected polyfill. Test constructor overloads, namespaces and generic platform APIs. Audit conflicting stdlib names and document replacements. Treat named foreign arguments as an investigation only: parameter renames and ambiguous overloads must not silently change calls.

### 05 · Foreign type fidelity

Keep lazy, cached references into TSRS for connected foreign expressions, preserving intermediate types for incomplete chains and Kysely-style completion. TSRS owns assignability, overloads, generics, conditional types, intersections, foreign brands and intentional `any`/`unknown`. Do not reinterpret a foreign brand as a native brand, invent a codec or accept a plain string where TSRS rejects it. Distinguish resolution failure from an intentionally unknown value. Exercise `AccessTokenClaims.exp`, `JwtRuntimeConfig.accessTokenTtlSeconds` and filtered `Type.values<Scope>()` without narrowing projections or tuple workarounds.

### 06 · Runtime narrowing

Use one runtime-checkability rule for `is`, `match error { is Error -> ..., _ -> ... }` and selective catches. No generated structural `Type.is`; use codecs for data validation. Accept explicitly declared predicates such as `value is string` only when both branches are justified. Leave imported predicates to TSRS. No inferred predicates or positive-only narrowing; partial tests can return Option or Result.

### 07 · Services, privacy and secrets

Use structs plus impl, closures and ordinary function fields, not methods inside record literals, DI or a service keyword. Only class-backed structs get `private` storage, lowered to JS `#` fields. Defaults are per instance. Prevent external construction requiring private data; use ordinary associated functions for authorized construction. Check private access against the emitting class's lexical scope. Unexported records provide no runtime secrecy.

Use real allowlist projections for outbound data. Keep `#[sensitive]` and `Debug.inspect` redaction separate from configurable diagnostics at known logging and serialization sinks, including nested paths. `Secret.wrap` and explicit `Secret.reveal` protect against accidental disclosure with private storage and redacted string, JSON and supported inspection output. Test Bun and Node separately; do not promise hostile-inspection resistance. Keep wrappers through Mutation and Changes history. No implicit codec reveal, automatic record `toJSON`, or non-enumerable-field policy.

### 08 · Generics and overloads

```tangi
#[overload]
export fn createRoster(team: Team) {
    match team {
        "mobility" -> createMobility(),
        "attack" | "defense" -> createFlat(team),
    }
}
```

Opt in to deriving public overloads from one exhaustive finite dispatch. Preserve each arm's checked result and a safe union fallback for dynamic callers. Reject overlapping or ambiguous dispatch, arbitrary guards and erased type tests. Emit one runtime match. Check compatible imported overloaded contracts under each applicable input, not just against the union. No repeated signatures, function clauses or type-level match language.

Support generic defaults, native and foreign constraints, contextual callbacks and `NoInfer<T>`. Verify a fallback cannot widen an inferred literal union, a schema determines handler input and output, and a map callback can still infer its result. No new inference attributes.

### 09 · Async orchestration

Exercise projection cooldowns, stale timer ownership, forced updates, reposts, rejection recovery, cancellation and shutdown with controlled clocks and explicit event traces. Keep these policies in application code using ordinary promises, AbortSignal, collections and cleanup. Document sharing active work, serializing every write and replacing pending updates as distinct cookbook patterns. No SingleFlight, keyed queue, coalescer, supervisor, new scheduler or concurrency package in this scope. Revisit library extraction only after independent uses establish a common contract.

### 10 · Declarations and fixes

One semantic contract across TS, JS and `--emit dts`. Preserve portable foreign references; ask TSRS for representable inferred types and diagnose unnameable exports rather than silently widening. Verify declaration maps for reexports, fields, overloads, classes and generated members against actual TSX navigation into `.tg`. Map generated members to the source responsible for them. Use existing API snapshots and compatibility checks; support entry discovery from package exports, including subpaths, without removing explicit entries.

Warn by default on missing public function return annotations, configurable by project. Share one edit between editor actions, `tangi check --fix --dry-run` and `tangi check --fix`. Respect complete contextual contracts. Only insert a nameable Tangi type after checking imports, shadowing, generic bindings and unchanged semantics in the combined overlay. Leave unsafe cases diagnostic-only with a reason. Verify a second fix does nothing. Test successful and rejected strict TS calls, emitted runtime behavior and property-based combinations of brands, defaults, optional fields, codecs, generics and derives.

### 11 · Workspace builds

`check`, `build` and `watch` discover existing workspace membership and package exports. Inside a package select it and required Tangi dependencies; at the workspace root select all Tangi packages. Support `--workspace`, `-p`/`--package` and explicit entries. Keep the `tangi` source condition for Tangi siblings and `types` plus `import`/`default` for built consumers. No new manifest, arbitrary package scripts or application process management.

Reuse the session engine across CLI, watch and LSP, with bounded parallelism and persistent compatible caches. Track source, consumed interfaces, runtime output, declarations, codegen inputs and resolution independently. Invalidate conservatively on uncertain settings, compiler changes or foreign graph edits. Preserve unchanged timestamps. Compare cold and incremental diagnostics and artifacts after body, signature, inline, reflection, default, export-map, lockfile, delete and rename edits.

Publish coherent successful outputs; retain the last good dependent set on failure, report stale packages and allow independent packages to advance. Remove only obsolete compiler-owned files. Show reasons via `--explain` and `--explain --json`. Extend `doctor` for missing, stale, misresolved or conflicting outputs. Offer build/watch editor actions with automatic builds opt-in only. Test a clean checkout, simultaneous editor and CLI activity, failure and recovery. No mandatory daemon, `tangi dev`, or command execution through watch.
