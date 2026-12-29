<p align="center">
  <img src="assets/logo.svg" alt="Tangi logo" width="128">
</p>

# Tangi

Tangi is a statically typed language that compiles to readable TypeScript. Compose transformations with pipes, match cases exhaustively, and handle missing values and errors with Option and Result.

[Guide](https://tangi.cowgoesmoo.org/) · [Agent reference](https://tangi.cowgoesmoo.org/reference.md) · [Moving from Floe](tangi-roadmap/COMPATIBILITY.md#upgrade-and-rollback)

Install with `mise use github:cowgoesmeow/tangi@0.47.0`, then run `mise exec -- tangi --version`. [Download the compiler, checksums and VSIX](https://github.com/cowgoesmeow/tangi/releases/tag/v0.47.0) or install [Tangi on Open VSX](https://open-vsx.org/extension/cowgoesmoo/tangi).

Build this checkout with `bun install --frozen-lockfile` and `cargo build --locked -p tangi`. Run `target/debug/tangi check examples/todo-app/src`. For [local Linux packages](docs/site/src/content/docs/docs/reference/cli.md#local-linux-packages), use `bun run dist:verify` on Linux x64 glibc.

> [!WARNING]
> **Tangi is experimental.** The language is pre-1.0, under active development, and should not be used in production. Expect bugs, rough edges, and breaking changes to the syntax, compiler output, and public APIs between releases. Pin your version and read the [CHANGELOG](CHANGELOG.md) before upgrading.

File builds use a single checked Oxc TypeScript/TSX target by default
(`--backend oxc` is also accepted; there is no legacy backend). Native Tangi
checking defines exports, and embedded TSRS checks generated bodies and emits
the authoritative declarations. Builds include source maps; plugins and watch
use the same checked target. See the [CLI reference](docs/site/src/content/docs/docs/reference/cli.md).

Use `if` / `else` expressions for boolean choices and `match` for patterns:

```tangi
const label = if age < 13 {
  "child"
} else if age < 18 {
  "teen"
} else {
  "adult"
}
```

Conditions must be boolean; braced branches and a final `else` are required.

```tangi
import trusted { useState } from "react"

struct User {
  name: string,
  role: string,
  active: boolean,
}

enum Status { Loading, Failed(string), Ready(Array<User>), }

export fn Dashboard(): JSX.Element {
  const (status, setStatus) = useState<Status>(Loading)

  status |> match {
    Loading -> <Spinner />,
    Failed(msg) -> <Alert message={msg} />,
    Ready(users) -> {
      const active = users
        |> filter(.active)
        |> sortBy(.name)

      <div>
        <h2>{active |> length} active</h2>
        {active |> map((u) =>
          <Card key={u.name} title={u.name} badge={u.role} />
        )}
      </div>
    },
  }
}
```

Named functions use `fn name(params): T { ... }`; the result annotation is optional.
Use `const` for immutable bindings and `let` only for mutable locals inside function
bodies. Closures use `=>`; match arms and function types keep `->`.
See the [syntax migration guide](docs/site/src/content/docs/docs/guide/from-typescript.md#migrating-older-tangi-syntax)
and [function-value reassignment example](docs/site/src/content/docs/docs/guide/functions.md#mutable-locals-and-function-values).

Structural aliases use `type Name = RHS`; nominal records use `struct Name { ... }`
and tagged variants use `enum Name { A, B(T), }`. Inherent methods use
`impl Name { fn method(self) { ... } }`, callable by dot or pipe.

**Upgrading Floe 0.35 source:** First rename `.fl` files to `.tg`, then preview `tangi migrate --from-035 --dry-run <path>`,
then run `tangi migrate --from-035 <path>` and review before formatting.
Old nominal `type` declarations must become `struct`/`enum`, not structural
`type` aliases. Trait `impl Trait for Name` and `import { for Name }` stay unchanged.
See the [data and methods guide](site/src/content/docs/language/data.md).

## Develop the documentation

Use the matching `tangi` release on `PATH` and the WebAssembly tools described below.
The static site has its own lockfile.

```sh
cd site
bun install --frozen-lockfile
bun run dev
```

After stopping the dev server, run `bun run check`, `bun run examples`,
`bun run build` and `bun run preview`. Search needs the built preview.
Publish only with owner approval: `bun run deploy` uploads `site/dist/` to `tangi-docs`.

## Run the playground

Install the WebAssembly target and the CLI matching `wasm-bindgen` in `Cargo.lock`:

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.115
bun install --frozen-lockfile
bun run build:playground
python3 -m http.server 8080 --bind 127.0.0.1 --directory playground
```

Open `http://127.0.0.1:8080/` over HTTP, not `file://`. The build also supplies the docs playground. `bun run dev:docs` builds the same compiler before serving `/playground/`.

## Compiler correctness tests

Install the locked dependencies with `bun install --frozen-lockfile`, then run:

```sh
cargo test --profile ci --locked -j2 -p tangi --test build_interop correctness
```

These bounded grammar-fuzz tests build actual Tangi programs, check their emitted
TypeScript with the checkout's pinned official TypeScript under `--strict`, and
compare Node results with an independently written TypeScript reference. The
fixed seed corpus combines generic calls, contextual closures, nested expressions,
tuples, generic record defaults, and both Option/Result branches. Invalid programs
must be rejected without publishing output; equivalent strict TS programs must
also fail. Focused regressions cover mixed runtime branches and strict consumers.
This is not exhaustive fuzzing and does not cover pipes or npm interop.

Record regressions distinguish literal absence (`[]`, `None`) from genuine
`unknown` inputs, including nested containers and named spreads. Unknown data
must be validated before it can fill concrete fields; another field cannot prove
its type. For aliased empty arrays, annotate the intended element type, for
example `const values: Array<number> = []`, rather than asking construction to
assume an `Array<unknown>` contains numbers. Records that preserve `unknown`
without narrowing it remain valid.

Replay or explore one deterministic unsigned 64-bit seed:

```sh
TANGI_CORRECTNESS_SEED=123 cargo test --profile ci --locked -j2 -p tangi --test build_interop correctness -- --nocapture
```

Failures print the seed and retain the complete temporary project (Tangi source,
TS reference, generated files and driver) when available. Keep a reduced failing
program as a focused regression when fixing a bug; do not replace the fixed corpus
with wall-clock randomness or weaken expected failures to accept diagnostics.

## Links

- [Website](https://tangi.cowgoesmoo.org)
- [Documentation](https://tangi.cowgoesmoo.org/start/)
- [Playground](https://tangi.cowgoesmoo.org/playground/)
- [Changelog](CHANGELOG.md)

## Acknowledgements

Tangi began with [Floe](https://github.com/floeorg/floe) and is developed independently. The [MIT license](LICENSE) preserves the original copyright notice. [Historical Floe downloads](https://github.com/cowgoesmeow/floe-releases/releases) remain separate.
