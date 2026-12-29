---
paths:
  - "**/*.tg"
  - "crates/**/*.rs"
  - "tangi-roadmap/**"
  - "scripts/**"
---

# Tangi Quality Rules

For roadmap tasks, reviews, releases or CLI upgrades, read [tangi-release](../skills/tangi-release/SKILL.md). For Tangi, one temporary JJ workspace and one draft PR cover the entire release, overriding generic per-issue worktree and PR rules. Use separate task commits and local checks. Never clean another project's workspaces.

Fix compiler limitations in `crates/`; never rewrite valid examples to hide them. Use the candidate binary, not the installed release, for compiler checks.

## Always write and update tests

Every compiler change must include tests:
- **Parser changes**: add parser unit tests
- **Checker changes**: add checker unit tests
- **Codegen changes**: add codegen snapshot tests
- **Bug fixes**: add a regression test that reproduces the bug
- **Modifications**: update ALL existing tests affected by the change, don't just add new ones

## Update all tooling

Every syntax or language change must also update:
- **Syntax highlighting**: tree-sitter grammar, TextMate grammar, Neovim queries (see `syntax-sources.md`)
- **LSP/IntelliSense**: completions, hover, diagnostics, go-to-definition
- **Type checker**: ensure new or changed syntax is fully checked
- **Formatter**: `tangi fmt` handles the new syntax correctly

## LSP integration tests

Build the CLI first (`cargo build --locked -p tangi`). Point pytest at that build, adjusting the path for a custom target directory or profile.
When adding or modifying LSP features, checker behavior, or language syntax:
- **Add test cases** to the appropriate file in `tests/lsp/` covering the new/changed behavior
- **Update existing test fixtures** if the change affects them (e.g. new keywords, renamed stdlib functions)
- **Run the suite** before considering the work done: `python3 -m pytest tests/lsp/ --tangi-bin=./target/debug/tangi`
- Run a subset with `-k`: `python3 -m pytest tests/lsp/ --tangi-bin=./target/debug/tangi -k "hover"`
- All tests must pass (0 failures)

## Tangi File Quality Gate

When creating or modifying `.tg` files, **always run these commands** before considering the work done:

```bash
tangi fmt <file-or-directory>
tangi check <file-or-directory>
tangi build <file-or-directory>
```

Run builds inside each example so `.tangi/` matches its TypeScript `rootDirs`.

## End-to-end verification

After compiler changes, verify the full pipeline:
1. `tangi check` passes on example apps
2. `tangi build` produces valid TypeScript
3. `bun run dev` / `bun run build` in example apps succeeds (Vite compiles the generated TS)

A feature is not done until the generated code actually runs.
