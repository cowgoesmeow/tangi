# Incremental migration: terminal width

This private experiment ports the width calculations of [fast-string-truncated-width 3.0.3](https://github.com/fabiospampinato/fast-string-truncated-width/tree/e9196041e6f9d05ac5ba49a0611b5eb60e8288f0/src), an MIT-licensed TypeScript dependency used by `fast-string-width`. See [LICENSE](LICENSE). It does not replace either installed package.

From the repo root, after `bun install --frozen-lockfile`:

```sh
FLOE="$PWD/target/ci/floe" bun run verify:migration
```

The check builds a separate copy of the package using its original export map. It checks compatibility in both directions with `floe api` and strict TypeScript, then compares every result field with the locked release in Node. An unmodified copy of `fast-string-width` resolves the migrated dependency. Set `FLOE_MIGRATION_KEEP=1` to inspect the printed directory. No downloads occur during verification.

## Where the boundary landed

`floe migrate src --analyze` on the three upstream modules with strict ES2022/bundler resolution validated **0 of 3** automatically. `types.ts` has optional properties; `utils.ts` and `index.ts` have initializers the converter cannot move safely. The original tsconfig also extends `tsex/tsconfig.json`; install the upstream development tools or supply a standalone config before interpreting analysis results.

The manual port keeps the public default export, optional parameters, sticky Unicode regular expressions and scanning loop in TypeScript. `src/width.fl` handles character classification, clipping, ellipsis reservation and result construction. Build the Floe module first and place its declaration beside the TypeScript caller for NodeNext resolution. The caller must pass UTF-16 offsets, not code point counts. In particular, changing the order in which unmatched runs and recognized blocks are charged changes truncation indices.

The parity corpus covers ANSI, CJK, combining marks, surrogate pairs, malformed input, controls, zero widths, explicit ellipsis widths and the scanner’s 1,000-character block boundary. This checks compatibility, not throughput or a complete automatic conversion.
