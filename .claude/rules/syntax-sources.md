# Syntax Highlighting Sources of Truth

When changing Tangi syntax (new keywords, operators, or language features), you MUST update ALL of these:

1. **Tree-sitter grammar** — `editors/tree-sitter-tangi/grammar.js` + `queries/highlights.scm`
   - Run `tree-sitter generate && tree-sitter test` after changes
2. **TextMate grammar** (VSCode) — `editors/vscode/syntaxes/tangi.tmLanguage.json`
3. **VSCode snippets** — `editors/vscode/snippets/tangi.json`
4. **Neovim queries** — `editors/neovim/queries/tangi/highlights.scm` (copy from tree-sitter)
5. **Site docs** — `docs/site/src/content/docs/`
6. **LLM reference** — `docs/llms.txt`

Also update test fixtures, example code, and README if affected.

There is NO Vim syntax file — Neovim uses tree-sitter directly.
