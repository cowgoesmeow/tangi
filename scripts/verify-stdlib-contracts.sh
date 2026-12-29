#!/usr/bin/env bash
# Focused strict-TS/Node fixtures followed by a registry-derived, honest inventory.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
out="${1:-target/stdlib-contracts}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
unset TANGI_STDLIB_FIXTURES_VERIFIED
cargo test --locked --profile ci -p tangi-core --test stdlib_audit_runtime roadmap_registry_contract_fixtures -- --exact --nocapture 2>&1 | tee "$out/runtime.log"
grep -Fq 'test result: ok. 1 passed; 0 failed;' "$out/runtime.log"
TANGI_STDLIB_FIXTURES_VERIFIED=1 TANGI_STDLIB_REPORT="$out/registry.txt"
export TANGI_STDLIB_FIXTURES_VERIFIED TANGI_STDLIB_REPORT
cargo test --locked --profile ci -p tangi-core --test stdlib_registry_report registry_contract_inventory -- --exact --nocapture 2>&1 | tee "$out/inventory.log"
grep -Fq 'test result: ok. 1 passed; 0 failed;' "$out/inventory.log"
test -s "$out/registry.txt"
printf 'Registry inventory: %s\nRuntime evidence: %s\n' "$out/registry.txt" "$out/runtime.log"
