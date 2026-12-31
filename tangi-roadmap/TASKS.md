# 0.50.0 · Derives and branded values

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.49.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Frozen contracts](PROPOSALS.md) · [Roadmap](README.md)

The D01–D14 decisions, including subentries, govern scope. Keep and Change are accepted; Skip and Defer are excluded. Reopen decisions only for concrete blockers. Preserve cross-release contracts without introducing later APIs early.

1. Declaration and field attributes, diagnostics, generated capabilities and expansion (D01, SR06).
2. Direct brand constructors, nominal identity across packages, opacity and migration (D02, [#29](https://github.com/cowgoesmeow/tangi/issues/29)).
3. Struct constructors, input types, inline defaults and explicit fallbacks (D03–D04, D11).
4. Brand validation, repeated checks, typed failures and property testing through underlying values (D05–D06, SR01).
5. Strict equality migration and explicit structural equality (D07).
6. Sorting and composable comparisons (D08).
7. Spreads, typed projection, patch generation, diff and structural sharing (D12–D14, SR06–SR07).
8. Sensitive data and inspection (D10).
9. Inlining, safe fusion, direct lowering, opt-out and explanations (D01d–D01g, SR07).
10. Integrated migration, differential tests, disposable Wavelength exercises, performance and release qualification (Q01–Q02, SR08).

Complete each feature across compiler, TypeScript consumers, diagnostics, formatter, editor tooling, examples, human tutorials and agent references. Preserve property testing through verification suspension (V00). Promotion requires explicit approval of the tested candidate.
