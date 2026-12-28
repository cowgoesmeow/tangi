# Floe 0.36.0-privfloe.2 — simplify application code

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
- [x] 29. Independent task reviews, integrated review and local release qualification

## Candidate evidence

[Draft #526](https://github.com/cowgoesmeow/privfloe/pull/526) targets dev. Independent reviewers checked the task ranges and integrated compiler. The final fixes prevent opaque constructor exports and local capture of forwarded method calls. Both passed strict TypeScript and Node regressions and independent re-review.

- Compiler `0dfa512f`: `bun run verify` passed (681 Rust test executions plus editor, contract and application checks). All 725 LSP cases, 90 grammar cases and 79 foreign, npm and codegen corpus cases passed. Production Clippy passed; repository-wide formatting and test-target lint debt remain outside that gate.
- The installed Neovim integration completed, navigated and ran tasks. VSIX 0.36.1 passed clean installation and same-profile upgrade with the original archive pins in `b7610ffe`. The packaging rebuild uses 0.36.101 with remapped release paths.
- Disposable floe-test passed its Floe test and 18 integration tests. A disposable wavelength-floe copy passed install, upgrade, mixed use and rollback. The originals were not upgraded.
- Archive and binary checksums, clean mise installs, strict declarations, Node/Bun consumers and rollback passed for Linux x64, Linux ARM64 (QEMU) and Windows x64 (Wine). Emulation does not qualify native hosts. Post-publication downloads remain a separate check.
- The [upgrade guide](../site/src/content/docs/start.md#upgrade-from-035) and examples built locally. The site, CLI and extension await release approval.

## Decisions and acceptance

An unmarked declaration stays in its file. Internal declarations cross files in the same package; exports form the public surface. Inherent impl modifiers supply defaults, explicit method modifiers override them, and methods cannot exceed the owner's visibility. Trait implementations follow the contract. Reject hidden types in public signatures and internal re-exports. Check packed artifacts without the original source tree.

Count annotations, casts, conversion helpers, nesting, effects and build steps against TypeScript counterparts. Require two independent applications and an explicit design decision before adding further syntax. Track native-host distribution and real rollback separately (#439, #440). Publication requires approval after independent review.
