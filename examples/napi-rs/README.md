# Calling a Rust addon from Tangi

Use napi-rs for the native build and packaging. Tangi can consume its generated declarations directly; no compiler hook, new backend or runtime dependency for JS-only projects is needed. Prefer a separate package when several apps share the addon. Add a TypeScript adapter only when the generated types lose information or callers need a different error contract.

## Run locally

From `examples/napi-rs/project`, with Tangi `0.41.0`, Rust, a native linker, Bun and Node on PATH:

```sh
bun install --frozen-lockfile
bun run build
bun run verify
bun run verify:declarations
bun run measure
node scripts/measure.mjs
```

The project has its own Cargo and Bun locks. `verify` unpacks the private package into an isolated consumer, checks and builds Tangi against both package exports, runs Node and Bun, and checks missing and invalid binaries in fresh processes. `verify:declarations` starts from clean sources, changes a Rust parameter from a number to a string in a temporary copy and requires the old Tangi call to fail after regeneration.

For editing, `bun run watch` serializes builds and queues a rebuild if a source changes mid-build. It watches source files, not generated outputs. The simple watcher reruns napi-rs even for a Tangi-only change. To skip that cost when the native API is unchanged, run `bun scripts/build.mjs` directly.

## Where the boundary belongs

1. `napi build` generates the `.node` binary, `index.cjs` loader and **`index.d.cts`**. A lone `.d.ts` beside `.cjs` produced TS7016 under NodeNext.
2. `tangi build src/ --root-dir . --emit js --out-dir dist` emits the Tangi and TypeScript modules and preserves the loader and declarations. The project root includes both `src/` and `native/`. The build script copies the dynamically selected `.node` files next to the loader; no second `tsc` emit is needed.
3. An external consumer imports `@tangi-example/native` or `@tangi-example/native/adapter`. The package owns binary selection. For distribution, use napi-rs platform packages rather than requiring users to install Rust. This private example packs local binaries, not a published multi-platform release.

`src/direct.tg` uses `import trusted` with generated types. It reads `classify(input).value` and propagates rejected promises. `tag: string` cannot prove an exhaustive set of cases. `src/adapter.ts` validates the tag before exposing a literal union, throws on an unknown tag and translates `later` rejections into failure values. `src/adapted.tg` exposes that contract. Loading an invalid library is a startup error, not a domain failure. Rust owns converted strings; the buffer example explicitly copies bytes so neither side can mutate the other's output. The numeric example wraps at `u32`, despite its JS declaration being `number`.

## Cross-platform probe

Use the existing `tangi-cross:gnu` Kiri image, npm, and an isolated Rust home containing the repository toolchain. Set `KIRI_CACHE` to the directory containing that `rustup/` home. In a separate scratch directory, run `xwin splat --output /absolute/path/to/sdk` after reviewing the Microsoft license. Do not pack the SDK. Then, from `project/`:

```sh
RUSTUP_HOME="$KIRI_CACHE/rustup" rustup target add aarch64-unknown-linux-gnu x86_64-pc-windows-msvc
XWIN_SDK=/absolute/path/to/sdk bun run verify:cross
```

The script vendors locked Rust sources, stages the packed JS and declarations without the host binary, then builds the target binaries offline in Kiri. The generated loader selects the correct binary without an environment override. Both Node and Bun passed the boundary assertions on Linux x64 (native), Linux ARM64 GNU (QEMU) and Windows x64 MSVC (Wine). The latter two used Node 22.23.5 and Bun 1.5.0. Emulation does not establish native OS installation or performance.

## RC1 measurements

Linux x64, Intel Core Ultra 9 285H, Rust 1.100.1 release build. A fresh project build with cached dependencies took 7.24 s. Warm medians over five fresh Bun processes: 388 ms for a no-change native build, 84 ms for a standalone Tangi check and 111 ms for JS emission plus copying the binary. The check is not an extra step in the build.

Median nanoseconds per call across five processes after 10,000 warmups; 200,000 increments or 50,000 tagged string calls per sample:

| Operation | Node 26.15.1 | Bun 1.4.5 |
| --- | ---: | ---: |
| JS increment | 4.4 | 2.9 |
| Native increment | 49.3 | 84.2 |
| Tangi calling native increment | 49.0 | 77.8 |
| Native uppercase and tagged reply | 266.1 | 310.3 |
| Tangi via validating adapter | 285.8 | 319.0 |

Batch meaningful work across the boundary. The wrapper and direct calls are close enough that these timings do not establish a wrapper speed advantage. The adapter adds validation and object creation; use it for the stronger contract, not for speed.
