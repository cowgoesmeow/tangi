# CLAUDE.md

## Tangi roadmap and release work

Follow [tangi-release](.claude/skills/tangi-release/SKILL.md) instead of the generic per-issue worktree, PR and hosted release rules. Use one temporary JJ workspace, one release bookmark and one draft PR to `dev` for the whole roadmap. Give each task its own commit, not a workspace or PR. Require independent review, local verification and explicit approval before promotion.

## Before Starting Any Issue - MANDATORY

**Read the relevant docs before writing code:**
- **`docs/llms.txt`** — syntax quick reference (what compiles to what)
- **`docs/site/src/content/docs/`** — user-facing reference and guides
- **`.claude/rules/architecture.md`** — compiler pipeline and module structure

## File Architecture Debt, Do Not Fix It In Place

**When you meet code that breaks SOLID or DRY, file it in the Tangi repository. Do not fix it inside the branch you are on.** A drive-by refactor hides inside a bug fix, and the review then covers two changes at once.

File it even when it sits far from your task. **The person who meets it is the only person who knows it is there.**

What counts:

- **Duplicate logic.** The same rule written twice. One copy gets the fix and the other becomes a bug.
- **One type, two definitions.** The same domain shape declared in two modules instead of imported.
- **A function with more than one job.** You cannot say what it does in one sentence.
- **A module that knows too much.** The checker reaching into codegen, or codegen re-deriving what the checker already decided.
- **A branch on a tag instead of a match.** An `if`/`else` chain over a discriminant, where the compiler cannot report a missing case.
- **A special case that stands in for a rule.** A hardcoded name, where the general mechanism should answer.
- **A cast or an `unknown`** that stands in for a type the code could name.

What does not count: **taste.** A pattern you would have written another way is not debt. Debt is a shape that will produce a wrong answer, or that already produced one.

Write the file and the line, the rule it breaks, what breaks later if nobody fixes it, and a points estimate.

## Recommended Crates

| Purpose | Crate |
|---|---|
| Error reporting | `ariadne` |
| CLI | `clap` |
| LSP | `tower-lsp` |
| File watching | `notify` |
| WASM | `wasm-bindgen` + `wasm-pack` |
| Typed errors | `thiserror` |
| CLI edge errors | `anyhow` |
| Snapshot testing | `insta` |
| Serialization | `serde` + `serde_json` |

Do **not** use parser generators (pest, nom, lalrpop). The parser is handwritten recursive descent for better error recovery and LSP integration.

## Tangi distribution

Use the local [release procedure](.claude/skills/tangi-release/SKILL.md). Keep hosted workflows disabled. The private source is `cowgoesmeow/tangi`; only qualified release assets belong in `cowgoesmeow/tangi-releases`. Use Bun for the `@tangilang/*` integration packages. Do not publish them to npm.
