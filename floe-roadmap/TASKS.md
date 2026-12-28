# Floe 0.36.0-privfloe.1 — simplify application code

[Draft #526](https://github.com/cowgoesmeow/privfloe/pull/526) · [0.35 baseline](https://github.com/cowgoesmeow/privfloe/tree/v0.35.0-privfloe.1/floe-roadmap) · [Exit criteria](README.md#e--simplify-application-code)

Foundation: structural type aliases, nominal structs and enums, inherent impls, generic struct methods, associated functions and explicit 0.35 migration. Preserve ordinary JavaScript values and TypeScript tooling.

## Data model

- [ ] 1. Enum methods and associated functions
- [ ] 2. Qualified enum constructors and patterns
- [ ] 3. Package visibility, per-method overrides, trait contracts and explicit public entry points
- [ ] 4. Inference across chained generic calls
- [ ] 5. First-class unbound method references
- [ ] 6. Assess derive against repeated application needs

## Application ergonomics

- [ ] 7. Record shorthand and update audit
- [ ] 8. Destructure parameters and callbacks
- [ ] 9. Guard clauses and early returns
- [ ] 10. Empty collection, callback and constructor inference
- [ ] 11. Async Result composition
- [ ] 12. Evaluate local pattern bindings

## TypeScript boundaries

- [ ] 13. Audit emitted TypeScript for new declarations
- [ ] 14. Cross-package nominal identity
- [ ] 15. Generic methods in packed packages
- [ ] 16. Contextual callback and object inference
- [ ] 17. Readable stable public declarations

## Editors and migration

- [ ] 18. Receiver-aware rename and references
- [ ] 19. Method and declaration code actions
- [ ] 20. Migrate resolvable method calls
- [ ] 21. Generic diagnostics and inferred types
- [ ] 22. Neovim, VS Code and playground parity

## Adoption and qualification

- [ ] 23. Checkout application comparison
- [ ] 24. Async confirmation and side-effect traces
- [ ] 25. Generic readings CLI
- [ ] 26. Mixed-language playground migration and tests
- [ ] 27. Rehearse migration on a disposable wavelength-floe copy
- [ ] 28. Compare CLI, editor and generated code against 0.35
- [ ] 29. Independent task reviews, integrated review and local release qualification

## Decisions and acceptance

An unmarked declaration stays in its file. Internal declarations cross files in the same package; exports form the public surface. Inherent impl modifiers supply defaults, explicit method modifiers override them, and methods cannot exceed the owner's visibility. Trait implementations follow the contract. Reject hidden types in public signatures and internal re-exports. Check packed artifacts without the original source tree.

Count annotations, casts, conversion helpers, nesting, effects and build steps against TypeScript counterparts. Require two independent applications and an explicit design decision before adding further syntax. Track native-host distribution and real rollback separately (#439, #440). Publication requires approval after independent review.
