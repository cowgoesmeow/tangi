# Floe 0.36.0-privfloe.1 — simplify application code

[Draft #526](https://github.com/cowgoesmeow/privfloe/pull/526) · [0.35 baseline](https://github.com/cowgoesmeow/privfloe/tree/v0.35.0-privfloe.1/floe-roadmap) · [Exit criteria](README.md#e--simplify-application-code)

Foundation: structural type aliases, nominal structs and enums, inherent impls, generic struct methods, associated functions and explicit 0.35 migration. Preserve ordinary JavaScript values and TypeScript tooling.

## Data model

- [x] 1. Enum methods and associated functions
- [x] 2. Qualified enum constructors and patterns
- [x] 3. Package visibility, per-method overrides, trait contracts and explicit public entry points
- [x] 4. Inference across chained generic calls
- [x] 5. First-class unbound method references
- [x] 6. Assess derive against repeated application needs

## Application ergonomics

- [x] 7. Record shorthand and update audit
- [x] 8. Destructure parameters and callbacks
- [x] 9. Guard clauses and early returns
- [x] 10. Empty collection, callback and constructor inference
- [x] 11. Async Result composition
- [x] 12. Evaluate local pattern bindings

## TypeScript boundaries

- [x] 13. Audit emitted TypeScript for new declarations
- [x] 14. Cross-package nominal identity
- [x] 15. Generic methods in packed packages
- [x] 16. Contextual callback and object inference
- [x] 17. Readable stable public declarations

## Editors and migration

- [x] 18. Receiver-aware rename and references
- [x] 19. Method and declaration code actions
- [x] 20. Migrate resolvable method calls
- [x] 21. Generic diagnostics and inferred types
- [x] 22. Neovim, VS Code and playground parity

## Adoption and qualification

- [x] 23. Checkout application comparison
- [x] 24. Async confirmation and side-effect traces
- [x] 25. Generic readings CLI
- [x] 26. Mixed-language playground migration and tests
- [x] 27. Rehearse migration on a disposable wavelength-floe copy
- [x] 28. [Compare CLI, editor and generated code against 0.35](BASELINE.md#036-qualification)
- [ ] 29. Independent task reviews, integrated review and local release qualification

## Decisions and acceptance

An unmarked declaration stays in its file. Internal declarations cross files in the same package; exports form the public surface. Inherent impl modifiers supply defaults, explicit method modifiers override them, and methods cannot exceed the owner's visibility. Trait implementations follow the contract. Reject hidden types in public signatures and internal re-exports. Check packed artifacts without the original source tree.

Count annotations, casts, conversion helpers, nesting, effects and build steps against TypeScript counterparts. Require two independent applications and an explicit design decision before adding further syntax. Track native-host distribution and real rollback separately (#439, #440). Publication requires approval after independent review.
