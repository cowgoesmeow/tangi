#!/usr/bin/env bash
# Local semantic contracts and strict checks of generated TypeScript.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PWD/node_modules/.bin:$PATH"
export RUSTFLAGS='-D warnings'
export CARGO_TARGET_DIR="$PWD/target"

verify() {
  node --version
  if [[ ! -x node_modules/.bin/tsc ]]; then
    echo "Missing local tsc. Run bun install --frozen-lockfile first." >&2
    return 2
  fi
  node_modules/.bin/tsc --version
  if [[ -z "${TANGI_PLAYWRIGHT_PROJECT:-}" ]]; then
    echo "Set TANGI_PLAYWRIGHT_PROJECT to an absolute project path with @playwright/test and Chromium installed (bunx playwright install chromium)." >&2
    return 2
  fi

  # Select each required suite independently: an empty suite cannot be hidden
  # by a successful test from another binary.
  local tests=(cargo nextest run --locked --cargo-profile ci --no-tests fail
               --run-ignored all --retries 0 --status-level pass --no-fail-fast)
  "${tests[@]}" -p tangi --test build_interop
  "${tests[@]}" -p tangi -E 'not binary(=build_interop)'
  # Bound hangs independently of compiler diagnostics and panic handling.
  timeout 30s "${tests[@]}" -p tangi-core --test robustness
  "${tests[@]}" -p tangi-core --lib -E 'test(=interop::wrapper::optional_parameter_tests::optional_field_unions_normalize_payloads_after_removing_absence)'
  "${tests[@]}" -p tangi-lsp --lib -E 'test(=tests::pattern_admissibility_editor_diagnostics_preserve_nested_ranges)'
  "${tests[@]}" -p tangi-core --test npm_call_resolution -E 'test(=private_record_intersections_preserve_every_parameter_field)'
  "${tests[@]}" -p tangi-lsp --lib -E 'test(=tests::imported_private_record_intersection_reports_missing_member_at_argument)'
  "${tests[@]}" -p tangi-core --lib -E 'test(runtime_narrowing_tests) | test(class_contract_tests) | test(checker::inspection::tests)'
  "${tests[@]}" -p tangi-core --lib -E 'test(loop_tests) | test(generated_consumer_checks) | test(conditional_records_may_choose) | test(native_exceptions_preserve) | test(emit_failures_)'
  "${tests[@]}" -p tangi-lsp --lib -E 'test(public_return_tests) | test(class_contract_tests) | test(foreign_completion_tests)'
  for suite in snapshot_errors parse_runtime npm_exports_resolution concurrency_runtime \
    checked_boundaries class_contracts native_collections_platform generic_parameter_fidelity \
    formatter_safety structural_records catalog_runtime schema_contract \
    record_alias_resolution native_intersection_resolution \
    foreign_authority sdk_probe_imports erased_payloads generic_call_contracts explicit_overloads promise_adoption promise_ownership_runtime \
    foreign_type_fidelity public_contract_declarations public_return_fixes \
    pattern_admissibility array_pattern_coverage named_variant_pattern_labels \
    function_contract_codegen function_contract_runtime \
    propagation_receiver_runtime implicit_async_lifting lifted_option_payloads native_response_contract \
    collect_boundaries stdlib_audit_runtime library_boundary_runtime stdlib_registry_report optional_import_boundary data_shapes union_boundary; do
    "${tests[@]}" -p tangi-core --test "$suite"
  done

  echo 'Checking generated example bodies with strict TypeScript.'
  cargo build --locked --profile ci -p tangi
  scripts/typecheck-emitted.sh "$CARGO_TARGET_DIR/ci/tangi"
  node scripts/verify-contracts.mjs "$CARGO_TARGET_DIR/ci/tangi"
  node tests/everyday/verify.mjs "$CARGO_TARGET_DIR/ci/tangi"
  bash scripts/verify-editors.sh "$CARGO_TARGET_DIR/ci/tangi"
  for app in hono-api stream-chat readings; do
    (cd "examples/$app" && PATH="$CARGO_TARGET_DIR/ci:$PATH" bun run test)
  done
}

mkdir -p target
log=target/verify.log
echo "Local verification log: $log"
verify 2>&1 | tee "$log"
