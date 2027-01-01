# 0.51.0 · JavaScript interoperability and predictable lowering

[Previous plan](https://github.com/cowgoesmeow/tangi/blob/v0.50.0/tangi-roadmap/TASKS.md) · [Baseline](BASELINE.md) · [Roadmap](README.md)

1. Structured typed MIR, selective ordered bindings, origin tracking, conservative effects, verification and inspection. Lower to Oxc without a runtime interpreter. No user-code evaluation at compile time.
2. Preserve precedence, single evaluation, receivers, constructor signatures and sync/async timing. Optimize only proven-safe operations. Explain transformations and skipped opportunities.
3. Structural TypeScript records, overloads, callback variance, field-path diagnostics, generic method inference and useful unbound-method warnings. Resolve host dependencies without duplicating class identity; preserve standalone builds and direct Bun/Vite consumption.
4. Native unions, discriminant narrowing, literal types, utility types, static reflection and readonly contracts. No automatic Option extraction from guards. Mutable collections by default, ordinary JS writes and statically checked tuple indexes.
5. Option record fields represent absence, distinct from null. Preserve imported required properties even when undefined is a legal value. Keep defaults and generic instantiation separate from key presence.
6. Sparse Mutation and historical Changes, typed entries, FieldMutation, no-op reference preservation, patch and diff, canonical boundary codecs and unambiguous plain input.
7. Native imports without trusted syntax or implicit wrapping. Native throw, never, expression try/catch/finally, explicit Result.try, orThrow and Error.fromUnknown. Strict primitive parsers.
8. Keyword and standard library collisions, explicit escape hatches, editor fixes and consistent highlighting. Remove the migrate command, not manual upgrade instructions.
9. Qualify against real consumers, optimized and unoptimized differential execution, emitted types, examples, editor tooling, documentation, package installation and release assets. Keep deployment and consumer pins gated on the verified candidate.

Compare the manual Beagle core port with its 0.50 baseline in a disposable external workspace. Do not copy application sources into this repository.
