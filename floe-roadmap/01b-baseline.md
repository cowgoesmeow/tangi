# 01b · TSRS CLI baseline

Both runs passed all 25 gates. The second started from a clean checkout of the same source. Tool versions, lockfile hashes, exit codes, test counts, generated grammar and per-code diagnostics matched. Both Vite `dist/` trees were byte-identical across runs. No setup failures or failed tests to triage.

Nextest run IDs: `35ac04be-0ade-424d-958e-b8a85608ccb0` (first), `2092ee4f-6cc9-4bb7-b033-c15b0a0191a2` (clean repeat).

Source snapshot `e2c96a1f506a48df008d19d93fdd2a07336f0118` (local JJ revision before this report), Linux x86_64. This measures the Bun/TSRS fork, not upstream. Use the [01a tool setup and lockfile hashes](STABILIZATION.md#01a--freeze-the-inputs). Both the Vite loader fix and the import-path Clippy fix are included.

## Inputs

Rust and Cargo 1.100.1, nextest 0.9.152, Node 22.23.5, Bun 1.4.5, Vite 8.2.1, tree-sitter 0.26.8, Python 3.12.3 and pytest 8.4.2. TSRS 7.1.0-rc.1 reports TypeScript 7.1.1-rc (`752806420946`); the independent emitted-body check uses official TypeScript 6.0.3.

## Results

| Gate | Exit | Observation |
|---|---:|---|
| Frozen install, CI workflow lint | 0 | All five integration packages built |
| Rust format, Clippy, build, docs | 0 | All documentation samples parsed; Cargo reports redundant `package.homepage` in `crates/floe-cli/Cargo.toml:8` (manifest warning) |
| nextest | 0 | 2,182 passed across 15 binaries, 0 failed, 0 skipped |
| LSP JSON-RPC | 0 | 296 passed, 0 failed, 0 skipped |
| Grammar generation, comparison, corpus | 0 | All six files identical, including `src/parser.c`; 63/63 parses passed |
| Floe format, check, build | 0 | 7 todo-app, 8 store, 1 hono-api files; no errors |
| Bun consumer checks | 0 | 7 todo-app and 9 store files; no type errors |
| Vite production bundles | 0 | Both React applications built |
| Official `tsc` ratchet | 0 | 25 diagnostics, **not** a clean type check |

| Diagnostic | Allowance | Measured | Delta |
|---|---:|---:|---:|
| TS18046 | 3 | 3 | 0 |
| TS2304 | 1 | 1 | 0 |
| TS2322 | 13 | 13 | 0 |
| TS2339 | 5 | 5 | 0 |
| TS2345 | 1 | 1 | 0 |
| TS2353 | 2 | 2 | 0 |

The consumer checks read generated files with `@ts-nocheck`. The [ratchet](../scripts/typecheck-emitted.sh) removes suppression in a temporary copy. Its exit status means no code exceeded its allowance, not that those diagnostics are acceptable for new fixtures.

## Reproduction

Start from the repository root after 01a setup, with the editor virtual environment active and `actionlint` available. Repeat in a second checkout without copying `target/`, `node_modules/`, `.floe/` or `dist/`.

```bash
set -eu
export RUSTFLAGS='-D warnings'
export FLOE="$PWD/target/ci/floe" PATH="$PWD/target/ci:$PWD/node_modules/.bin:$PATH"
bun install --frozen-lockfile
actionlint .github/disabled-workflows/ci.yml
cargo fmt -- --check
cargo nextest run --locked --cargo-profile ci --no-fail-fast
cargo clippy --locked --profile ci -- -D warnings
cargo build --locked --profile ci
cargo run --locked --profile ci -p floe-doc-check -- docs/site/ docs/llms.txt README.md
(
  cd editors/tree-sitter-floe
  manifest() { find src -type f -print0 | sort -z | xargs -0 sha256sum; }
  before=$(mktemp); trap 'rm -f "$before"' EXIT
  manifest > "$before"
  tree-sitter generate
  manifest | diff -u "$before" -
  tree-sitter test
)
python3 -m pytest tests/lsp/ --floe-bin=./target/ci/floe -v --tb=short
for app in todo-app store hono-api; do
  (cd "examples/$app" && "$FLOE" fmt --check src/ && "$FLOE" check src/ && "$FLOE" build src/)
done
for app in todo-app store; do
  bun check --no-script --noEmit -p "examples/$app/tsconfig.json"
  bun run --cwd "examples/$app" build
done
./scripts/typecheck-emitted.sh ./target/ci/floe
```
