# TSRS feasibility experiments and architecture decision

## Objective

Determine whether TSRS can replace Floe's probe/DTS/hover-based interop and whether it can also own much of Floe's primary type inference. Do this before a large checker rewrite. Time-box the initial experiments to approximately one engineering week; estimates are planning assumptions, not measured durations.

## Setup

Create `experiments/tsrs-interop` as a small isolated Rust workspace. Pin Floe, TSRS and Oxc revisions and compatible Rust toolchain; record `rustc --version`, compiler version, lockfiles, platform and commands. Inspect `tsrs_api::Session`, `SessionOptions`, its integration tests and snapshot lifecycle; use those exact APIs, not guessed snippets. Inspect the published crate availability and MSRV compatibility. Keep a second adapter for persistent `tsrs --api` if direct embedding is blocked. Use official TypeScript matching TSRS's pinned reference version for differential checking, default mode rather than `--fast`.

```text
experiments/tsrs-interop/
  Cargo.toml
  rust-toolchain.toml
  src/{main,session,virtual_files,types,diagnostics}.rs
  fixtures/{local,overloads,generics,workspace,zod,hono,react,kysely}/
  results/{compatibility.json,benchmarks.json,decision.md}
```

## E1 — Native session and structured type queries

Load a real tsconfig with strict checking and local TypeScript exports. Query an exported function, its signatures, type parameters, an inferred return, record properties and source location. Exercise type handles across snapshot update and release. Use the actual API request/session mechanism if a convenient high-level Rust interface does not exist. Record whether direct in-process calls are possible without Node or Go. Test failure recovery and teardown.

Fixture:

```ts
export function identity<T>(value: T): T { return value; }
export function select(x: string): number;
export function select(x: number): string;
export function select(x: string | number): number | string {
  return typeof x === 'string' ? x.length : String(x);
}
const a = identity({ id: 1, name: 'Floe' });
const b = select('hello');
const c = select(42);
```

Expected: `a` has number `id` and string `name`; `b` is number; `c` is string. Inspect structured flags/properties/signatures, not formatted type text. Query an unknown export, invalid argument and stale handle; all must produce controlled failures. Compare diagnostics against reference TS. Exit: repeatable Rust executable and fixture assertions.

## E2 — Virtual files and incremental snapshots

Overlay a virtual TS module importing real local sources and one generated Floe declaration. No temporary on-disk files in the preferred path. Modify virtual content and then a real dependency declaration, config alias, and a package version; ensure snapshots invalidate correctly. Include a Unicode identifier or astral character before a diagnostic and map positions back to Floe byte spans. Test cross-module resolution and generated file exclusion from production output.

Record cold load, first query, warm update/query p50/p95, memory RSS and snapshot release behavior (at least 30 warm iterations, 5 cold runs; report machine). Compare against current Floe interop for equivalent fixtures if feasible; don't infer speed from upstream marketing. Exit: correct results and no stale handles or diagnostics; no obvious unbounded growth in repeated update/release loop.

## E3 — Real foreign type inference

Pin package versions in fixtures. Use virtual expressions to give TSRS the same contextual typing that real TS sees. Test:

| Fixture | Required assertion |
|---|---|
| Local generic function | Type parameters instantiated; shape preserved |
| Overloads | Correct signature and return, invalid calls diagnosed |
| Zod | `z.object(...).parse(input)` returns inferred record; nested optional fields |
| Hono | Context/environment generics and handler callback types |
| React | `useState<T>` tuple, callback contextual type; no JSX requirement for first slice |
| date-fns | Simple imports and overloads |
| Workspace | aliases, tsconfig extends, reexports, declarations |
| Kysely (stretch) | schema-dependent chained return; no eager recursive expansion |
| Drizzle / Effect / AI SDK (stretch) | conditional/mapped types, callbacks, promise/stream types |

Example Zod virtual source:

```ts
import { z } from 'zod';
declare const input: unknown;
const schema = z.object({ name: z.string(), age: z.number() });
const user = schema.parse(input);
```

Assert structured property types and compare diagnostics against official TS. Explicitly record unsupported cases; do not silently map them to `any`.

## E4 — Compare hybrid and TS-backed primary checker

Implement two tiny vertical slices, not two whole compilers.

A. Hybrid: existing Floe inference for native expressions; use TSRS for foreign calls/members and contextual signatures. B. TS-backed: lower a restricted Floe program to virtual TypeScript, query TSRS for inferred types, and apply Floe-specific checks for nominality, effects, exhaustiveness, immutability and explicit error handling. C. Modifying TSRS internals is rejected unless a compelling blocker is demonstrated; maintaining a TS compiler fork is out of scope.

Test the same source corpus in A and B: primitive arithmetic, inferred closure parameter, polymorphic identity, recursive function, generic record, generic imported callback, pipe with shadowing, partial application, ADT constructor, nonexhaustive match, same-named nominal types, Result early return, nullable foreign call, async rejection and trait method ambiguity. Include invalid variants of each. Require diagnostics on original Floe spans, not generated TS names. Record where type information is needed before virtual code can be generated (especially type-directed pipe/trait dispatch). A bounded refinement loop must have an explicit termination/error policy; no speculative infinite type-query cycles.

Example virtual lowering for match (illustrative, not the current ABI):

```ts
type State = { tag: 'Loading' } | { tag: 'Ready'; value: string };
function describe(s: State): string {
  switch (s.tag) {
    case 'Loading': return 'loading';
    case 'Ready': return s.value;
    default: { const exhaustive: never = s; return exhaustive; }
  }
}
```

TS structural compatibility and readonly annotations are not sufficient to enforce all Floe semantics. Test known escape hatches (`any`, assertions, mutable aliases, optional properties, variance) and enforce a clear policy. Avoid assuming TS exhaustiveness covers all Floe pattern forms.

## Decision gate (ADR-001)

| Criterion | Hybrid A | TS-backed B |
|---|---|---|
| Correct positive/negative fixtures | required | required |
| Type-directed dispatch and generic callbacks | required | required |
| Sound Floe-specific restrictions | required | required |
| Diagnostics mapped to original source | required | required |
| Query complexity / latency | measure | measure |
| Custom code and maintenance | estimate after spike | estimate after spike |

Choose A by default if B cannot express the supported subset without large amounts of duplicate inference or unstable multi-pass lowering. Choose B only if it passes the required fixture corpus and demonstrably reduces semantic duplication. Use a hybrid design if native Floe and foreign types need distinct treatment. If direct embedding fails, use persistent TSRS protocol adapter; if TSRS parity fails on required cases, evaluate an official TypeScript adapter for those projects with explicit selection and no silent fallback. Record selected approach, evidence, rejected alternatives, risks and rollback. Do not make Salsa or N-API decisions until profiling identifies need.

## E5 — Oxc backend sanity spike (parallel)

Construct a small typed TS module with Oxc AstBuilder, print TS, validate with official TypeScript, transform to JS and execute. Include generic export, tagged union, reserved names, JSX if supported, source mapping of one thrown error and declaration output. Compare Oxc isolated declarations with TSRS declaration emission; document constraints and any need for explicit export annotations. Verify compatible crate versions and target AST span conventions. Exit: exact test assertions, not just compilable Rust code.
