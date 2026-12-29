# Task 41 — What can replace Tangi's TypeScript adapters?

**Use the pinned TSRS program for semantic queries. Keep Oxc for syntax and binding.** No production change. This extends [ADR-001](ADR-001.md) and [ADR-002](ADR-002.md) on `dev` at `68464ed3` (TSRS 7.1.0-rc.1, Oxc 0.129.0, Rust 1.100.1). It establishes feasibility, not speed or parity across npm. Measure before switching implementations.

## Reproduce from the repository root

```sh
bun install --frozen-lockfile
(cd experiments/tsrs-interop && bun install --frozen-lockfile)
cargo nextest run --locked --cargo-profile ci -p tangi-core -p tangi-lsp -p tangi \
  -E 'test(interop::native::) | test(linked_source_calls_refresh) | test(fluent_method_hover) | (binary(build_interop) & (test(oxc::) | test(foreign::)))'
cargo build --locked --profile ci -p tangi
TANGI="${CARGO_TARGET_DIR:-target}/ci/tangi" bun run experiments/tsrs-interop/fixtures/react19/verify.ts
```

Local Linux result: 26 tests passed, including strict TS consumers and runtime checks. React 19 passed SSR, refs, children, events and invalid props. The linked-package probe uses Unix symlinks. The full compatibility and performance baseline is task 42.

## Four paths today

CLI and `tangi-lsp/src/lib.rs` both call `PackageCompiler::analyse_parsed` in `tangi-core/src/build/package_compiler.rs`. `TsrsResolver::resolve_imports` supplies exports, per-expression calls and diagnostics to `analyse::analyse_parsed`. Eligibility is per **file**: `boundary::resolve` returning `None` selects `declaration_imports`; a semantic error is not permission to retry. The LSP consumes this analysis, but hover documentation and definitions also follow `foreign::resolve_symbol` and `resolve_definition` through Oxc, not the checker symbol.

| Source and fixture | Checker and editor | Successful build |
|---|---|---|
| `pick(n)` via `./index` re-export in `foreign_overloads_and_generics_are_instantiated_per_use` | Imports used as calls fit `Plan::collect_calls`. `.tangi-foreign.ts` supplies the argument context. `Snapshot::call_signature` returns the selected overload per use, so string and number calls do not share an answer. Editor navigation separately follows the re-export. | The consumer sees the concrete result of each exported wrapper, not the synthetic probe. |
| `local.next().label` in `opaque_receivers_check_each_selected_field` | `FieldReads` tracks bindings; `Plan::resolve_reads` queries the selected property on its producer. The checker receives a narrow receiver record. Editor hover depends on the instantiated receiver, not just the SDK declaration. | The wrapper returns `string`; execution reads `Ada`. Missing and unchecked selections are rejected before publishing. |
| `<Panel title={label} ref={buttonRef}>` in `fixtures/react19/main.tg` | JSX-only references cannot satisfy the call plan. `declaration_imports` emits and reparses probes; `boundary::jsx::check` opens a separate `.tangi-foreign.tsx` project for imported component diagnostics. Regions map errors back to props. Intrinsic event handling is not that component check. | The real TSX module, not the diagnostic overlay, supplies declarations. The fixture renders the component and checks ref and event behavior. |
| `invoke(1)` from `linked` in `linked_source_calls_refresh_formals_and_diagnostics` | A named alias still fits the call plan. `SourceGraph::collect` supplies the linked `source` target before `dist` exists. Changing the formal to string invalidates the answer. The LSP gets dependency paths with the analysis. | `SourceGraph::deployment` makes implementations available for emit without substituting a checkout path in the public specifier. The resolver test alone does not establish deployment parity. |

All four build paths converge at `backend::generate`/`emit` and `tangi-cli/src/emit.rs::artifacts`. `native/emit.rs::Project::emit` uses a separate TSRS project for consumer declarations (`.d.tg.ts` with TS, `.d.ts` with JS). This is distinct from temporary `probe_declarations` and the non-mapped `generate_dts` stub path. LSP analysis does not require a deployment build.

## API evidence

[Typed probe](../../../crates/tangi-core/src/interop/native/capabilities.rs): `Session::snapshot_data` → `get_program` → `Program::get_type_checker` works without adding dependencies. `get_node_at_position` returns a containing node, **not** an identifier or string token. Use the call's expression and `file.imports()` for the actual nodes. A module lookup requires a string-like specifier. Keep types in one checker lease and drop it before making session queries. Do not mix checker identities or carry pointers across updates.

| Operation | Public typed Rust evidence | In-process request alternative |
|---|---|---|
| Expression and selected call | `get_type_at_location`, `get_resolved_signature_exported`, `get_return_type_of_signature_exported` agree on `number` | Existing `getTypeAtPosition`, `getResolvedSignature`, `getReturnTypeOfSignature`; currently scans by call end and converts node handles. |
| Context and assignability | `get_contextual_type_for_argument_at_index_exported` accepts the inferred callback and rejects a number via `is_type_assignable_to_exported`; callback parameter is `string` | `getContextualType` and `isTypeAssignableTo` are registered in `tsrs_api/src/checker/dispatch.rs` (source inspection, not benchmarked). |
| Definition and resolution | `get_symbol_at_location_exported` → `get_aliased_symbol` → declaration in `sdk.d.ts`; `get_resolved_module_from_module_specifier` selects the same file | `getSymbolAtPosition` and `getAliasedSymbol` exist. An alias target is not a trace of failed lookup candidates. |
| Selected fields | Full `Row` projection returns only a name. The existing bridge reads `label: string`, reports missing `lable`, rejects `payload: unknown` at projection and infers `row.next().next().label: string`. | `getPropertyOfType` and symbol type queries suffice for these selections. TS permits reading `unknown`; Tangi owns the rejection of unchecked results. |
| Revision and diagnostics | No direct checker replacement required. `snapshot_replaces_virtual_source_and_reports_utf8_ranges` and `warm_queries_switch_roots_and_refresh_disk_declarations` exercise the current session. | Keep `createSnapshot`, `updateSnapshot`, `release`, syntactic/semantic diagnostics and UTF-16 to byte mapping. |
| Emit | [Oxc comparison](../../../crates/tangi-cli/tests/build_interop/oxc.rs): annotated exports pass mutual consumer checks. For `export const count = size()` isolated declarations report TS9010. | TSRS `emitToString` infers `count: number`. Do not replace project emit with isolated emit. |

**Internal-only:** `tsrs_api`'s `checker::setup::Setup` and its registry/lease plumbing are not a public adapter. Use the public program lease, not those internals or protocol type IDs passed as pointers. **Missing:** neither engine knows Tangi expression IDs, effects, trust, nullable conversion, source-first policy or diagnostic origins. No tested single API supplies a complete invalidation graph or an editor answer for incomplete Tangi input. **Upgrade/upstream:** none needed for the probes. If failed-resolution dependencies or stable cross-revision symbol identity become necessary, establish a minimal upstream case first; retain explicit tracking and re-query for now.

## Removal gates

Names below are relative to `crates/tangi-core/src/interop` unless qualified. A gate is a condition for deletion, not a claim that the current probes cover every case.

| Task / current owner | Candidate replacement | Required parity before deletion |
|---|---|---|
| 43 `native.rs::Project::snapshot`, `boundary/jsx.rs::check`, `native/emit.rs` project setup | Shared lifecycle, separate query and emit options | Warm edit, disk edit, root switch and UTF-8 tests above; add unsaved dependency, stale handle and recovery cases. |
| 44 `boundary.rs::Plan`, JSX plan, `Snapshot::call_signature` tree scan | One scoped TS/TSX overlay and origin index | React 19 fixture, contextual callback and overload error spans; add nested shadowing and Unicode call ranges. |
| 45–46 `native/projection.rs`, `FieldReads`, `resolve_reads`, `tsrs/probe_gen.rs` fingerprints | Query selected expressions and signatures in a revision; project only Tangi-facing values | Both recursive probes, `foreign_any_is_not_an_unchecked_success`, fluent generics and overloads; add optional fields, callable intersections and caught versus trusted results. |
| 47 `run_probe`, `dts.rs::parse_dts_exports_from_str`, `enhance_import_types`, `typeof_resolve::resolve_typeof_types`, `collect_generic_param_defs` | TSRS symbols and instantiated types, not printed declarations | Default re-export positive/negative tests; require `typeof`, merged intersections, partial defaults, Hono and type/value namespaces before removing all readers. |
| 48 `package_exports::find_package_dts`, `ambient::parse_ambient_config`, `SourceGraph` discovery | Program resolution and ambient symbols; retain Tangi overlays and runtime conditions | Linked refresh and TSX re-export tests; add conditional exports, global augmentation, missing package E013 and deployed specifier checks. |
| 49 `tangi-lsp/src/foreign.rs::resolve_path` and reconstructed editor types | Shared declaration locations, contextual signatures and completions | `fluent_method_hover_uses_the_instantiated_receiver`; add live alias/re-export definitions, docs, completions, signature help and broken-buffer recovery. |
| 50 `codegen/typescript/generator.rs` → `generate_dts` | Native TSRS consumer emit | Both Oxc declaration comparisons; require strict consumers in both modes and inventory WASM, snapshot and incomplete-buffer callers first. |
| 51 `backend.rs::generate` / `emit` intermediate text | Construct Oxc nodes directly where equivalent | `oxc::` ABI, nullish, stack and runtime tests; add ESM, evaluation order and JSX map comparisons before replacing a conversion. |
