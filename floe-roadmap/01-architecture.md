# Architecture and concrete compiler contracts

## 1. Principles and non-goals

- One authority per semantic decision; no codegen overload resolution or type inference.
- Floe owns language guarantees, evaluation order, pattern matching, nominal identities, Result/Option and foreign conversions. TSRS owns TypeScript type semantics. Oxc owns target syntax/printing/transformation if the spike succeeds.
- Unsupported constructs must diagnose, not silently emit placeholders, unchecked `any`, or incorrect declarations.
- Preserve existing source syntax and documented ABI unless a reviewed migration ADR changes them. Initially support functions, closures, records, tuples, ADTs, pipes, generics, match, Result/Option, async and module boundaries. Gate unverified traits, advanced JSX and complex foreign types explicitly.
- No new package manager, macro system, compiler self-hosting or full TypeScript implementation in Floe.

## 2. Logical compiler pipeline

```mermaid
flowchart TD
  A[Floe source] --> B[Rowan CST and parser]
  B --> C[HIR and name resolution]
  C --> D[Semantic analysis]
  T[TSRS project and checker] <--> D
  N[TS sources and npm declarations] --> T
  D --> E[Resolved typed HIR]
  E --> F[Semantic lowering]
  F --> G[Oxc target AST]
  G --> H[TS or TSX and source maps]
  H --> I[Independent TS validation]
  G --> J[JS transform and source maps]
  E --> K[Public interface and declarations]
```

The TS-backed checker alternative adds virtual TS generation and a query/refinement cycle at D. Keep the legacy emitter until tests prove the replacement. Keep logical modules within `floe-core` before splitting Cargo crates; this avoids premature cross-crate dependencies.

```text
floe-core/src/
  syntax/          # existing parser/CST/formatter
  hir/             # source-level lowered constructs
  semantic/        # symbol/type identities, diagnostics, resolution
  interop/         # TS engine adapter, conversion plans, virtual files
  lowering/        # explicit control flow and runtime operations
  backend/         # legacy and Oxc emitters
  project/         # module graph, build plans, invalidation
  source/          # file IDs, byte offsets and UTF-16 conversions
```

## 3. Semantic identities and authoritative HIR

Illustrative interfaces (adapt to existing `TypedProgram` / `ExprId` rather than duplicate ASTs):

```rust
struct ModuleId(u32);
struct SymbolId(u32);
struct TypeId(u32);
struct ExprId(u32);
struct VariantId(u32);
struct CallableId(u32);
struct SourceSpan { file: FileId, start_byte: u32, end_byte: u32 }
struct TypedExpr { kind: TypedExprKind, ty: TypeId, span: SourceSpan }
enum TypedExprKind {
    Local(SymbolId),
    Call { target: CallableId, args: Vec<ExprId>, type_args: Vec<TypeId> },
    ForeignCall { target: ForeignSymbolId, args: Vec<ExprId>, plan: BoundaryPlan },
    Construct { variant: VariantId, fields: Vec<ExprId> },
    Match { subject: ExprId, arms: Vec<TypedArm> },
    Invalid(DiagnosticId),
}
```

Intern types within a compilation context; nominal identity includes the defining module/declaration. Do not promise numeric IDs are stable across process restarts. Serialize stable declaration keys if persisted. Typed HIR must record callable identity, selected overload/trait, instantiation, argument ordering, default arguments, variant layout, foreign conversions and source origin. An invalid expression can exist for editor recovery but cannot reach production emission. Backend can generate hygienic names from IDs; it cannot re-resolve them. Preserve lexical scope and name shadowing.

## 4. Foreign engine boundary

```rust
trait ForeignTypeEngine {
    fn open_project(&mut self, config: ProjectConfig) -> Result<ProjectRevision, ForeignError>;
    fn update_files(&mut self, changes: &[FileChange]) -> Result<ProjectRevision, ForeignError>;
    fn resolve_export(&mut self, project: ProjectRevision, module: ModuleKey, name: &str)
        -> Result<ForeignTypeRef, ForeignError>;
    fn type_at(&mut self, project: ProjectRevision, location: VirtualLocation)
        -> Result<ForeignTypeRef, ForeignError>;
    fn describe_type(&mut self, ty: ForeignTypeRef) -> Result<TypeDescription, ForeignError>;
    fn diagnostics(&mut self, project: ProjectRevision) -> Result<Vec<ForeignDiagnostic>, ForeignError>;
}
```

This is a Floe adapter interface, not the actual TSRS API. Resolve member/call/signature through native structured queries where available; otherwise materialize a real virtual expression and ask the checker at its location. Do not assume TSRS exposes a direct arbitrary `resolve_call(types...)` operation. Use batch requests where available. Never infer from rendered hover strings. Preserve opaque foreign type handles for complex types, query properties/signatures lazily, use recursion/cycle guards and query budgets. Snapshot-owned handles must carry project and revision, be invalidated/reacquired on revision changes, and never be serialized. A stale query returns a typed error. Persist only portable descriptions or keys. No silent `any` fallback.

Use a deterministic virtual filename relative to the source file/project. Overlay real TS sources, generated Floe interfaces and analysis-only files with the TSRS VFS, preserving module specifier context. Maintain byte/UTF-16 mapping from virtual nodes to Floe spans. Prevent generated analysis files from leaking into deployable output. If in-process API is impractical, use a persistent TSRS API process behind the same adapter; official TypeScript remains a differential oracle.

## 5. ABI and language semantics (decisions to freeze)

Inventory current runtime representations before selecting changes. Proposed defaults below are policy candidates, not a description of current code.

| Boundary | Required decision/test |
|---|---|
| ADT | Stable discriminant and payload layout; nominal declaration identity; constructor collision tests |
| Option | Distinguish absence from value; define mapping for null and undefined; test nested Option and optional properties |
| Settable | Preserve omitted vs null vs concrete value where TS distinguishes them |
| Result | Stable success/error representation; no catch of errors outside the intended foreign call |
| Untrusted sync call | Evaluate arguments once in specified order; catch call failure; normalize thrown unknown values with preserved cause |
| Untrusted async call | Explicitly define Promise<Result<T,E>> vs Result<Promise<T>,E>; cover sync throw and rejection; no accidental double wrapping |
| Trusted call | Explicit opt-in; no automatic catch; type checking still mandatory |
| any/unknown | Import `any` as unknown or reject in strict mode; require narrowing/validation before unsafe use |
| parse<T> | Recursively validate supported shapes; reject unsupported runtime types; handle cycles and optional fields deliberately |
| Equality | Define primitive, structural and reference semantics, cycles, NaN and signed zero |
| Immutability | Specify shallow vs deep and foreign mutable aliasing; TS readonly alone is not a runtime guarantee |
| Generics/traits | Define inference, constraints, dispatch, ambiguity and unsupported cases |
| Numeric semantics | Specify JS number behavior, not Rust integer semantics |

Keep conversion plans directional and composable:

```rust
enum Conversion {
    Identity,
    NullableToOption(NullPolicy),
    OptionToNullable(NullPolicy),
    CatchExceptionAsResult,
    CatchRejectionAsResult,
    ValidateUnknown(TypeId),
    Compose(Vec<Conversion>),
}
struct BoundaryPlan { arguments: Vec<Conversion>, returns: Conversion }
```

Do not assume branded TypeScript types alone enforce Floe nominality: enforce it in Floe and test TS assignments as appropriate. Decide whether TS exports expose Floe tags or idiomatic nullable/throwing adapters. Preserve a documented stable ABI; generate consumer declarations accordingly.

## 6. Semantic lowering and Oxc backend

Lower pipes, partial application, match, guards, early Result propagation, traits and interop operations to explicit temporaries, calls, branches and returns. Preserve side effects, short-circuiting, closure capture, async context and exception scopes. Evaluate match scrutinee once. Avoid a CFG/SSA redesign unless necessary; a small structured IR is enough for the first release.

```rust
trait Backend {
    fn emit(&self, module: &LoweredModule, options: &EmitOptions)
        -> Result<EmitOutput, CompileError>;
}
struct EmitOutput {
    ts: Option<String>, js: Option<String>, declarations: Option<String>,
    maps: Vec<SourceMap>,
}
```

Oxc AstBuilder should construct target nodes; Oxc codegen prints them. Oxc semantic analysis validates target binding/scopes, not TS types. Use Oxc transformer for JS where useful; independently check generated TS with pinned TypeScript. Generate explicit export signatures and evaluate Oxc isolated declarations vs TSRS declaration emit vs existing emitter. Select one authoritative public interface; avoid two independent ABI implementations. Source maps must refer to original Floe source; do not assume generated AST spans automatically produce correct maps. Compose maps across TS→JS transformations and validate with runtime stack traces. Arena-allocated Oxc nodes stay inside an emission operation, not a persistent DB.

## 7. Project and module resolution

Use TSRS as authority for foreign **type** resolution if the prototype passes. Use Oxc Resolver or bundler/runtime resolution for runtime paths as needed; they are not interchangeable. Floe owns `.fl` source discovery and maps source identity to generated implementation/declaration identity. Track separate type and runtime resolution with the same project context and diagnose incompatible outputs.

Required cases: relative `.fl`/`.ts`/`.tsx`, workspace packages, tsconfig extends/paths/references, npm exports/imports/conditions/typesVersions, reexports, Node builtins, Bun types, ESM. Initially choose ESM + bundler resolution; explicitly defer CJS and unsupported Yarn PnP modes. Preserve original extensions or rewrite to actual emitted runtime paths deliberately. Do not let a deleted `.fl` resolve through stale output.

## 8. Build, cache, tooling and integration

Start with clean deterministic builds. Build manifest records generated files; remove stale owned outputs safely, write atomically, never delete handwritten files or escape the output directory. Failed build must not publish partial output as valid. Cache keys include compiler and engine versions, source, transitive interface hashes, config, relevant declaration/package metadata, lockfile, resolution conditions and target. Test deletion, rename, config and dependency upgrades. A clean rebuild is always the oracle.

Introduce Salsa only after measuring remaining redundant Floe work; TSRS already owns its own project snapshots. Do not store live foreign handles as persistent Salsa values; keep owned semantic results with revision dependencies. Use unified source mapping for CLI/LSP, UTF-16 conversions, diagnostic codes and related spans. Formatter must preserve comments and be idempotent. Avoid automatic formatting until those tests pass.

Proposed CLI: `floe check`, `floe build --backend oxc --emit ts`, `floe build --emit js,dts`, `floe watch`. Later expose persistent native compiler through napi-rs, with Node/Bun runtime tests and no mandatory Go/Node subprocess for the embedded path. Bun and Vite integrations must consume the same compiler API/manifest, not duplicate output path logic. Publish plain JS and declarations for consumers without Floe installed. Use source TS output as migration/escape hatch.
