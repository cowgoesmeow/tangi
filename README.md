<p align="center">
  <img src="assets/logo.svg" alt="Floe logo" width="128">
</p>

Install the CLI with [mise](docs/site/src/content/docs/docs/guide/installation.md#install-the-compiler). The local tarballs below are for testing this checkout.

**Private fork · `0.10.0-privfloe.1`.** On Linux x64 glibc, run `bun install --frozen-lockfile` then `bun run dist:verify`. Install from [local tarballs](docs/site/src/content/docs/docs/reference/cli.md#local-linux-packages), not upstream registries. See [migration and rollback](CHANGELOG.md#migration).

A functional language that compiles to TypeScript. Pipes, pattern matching, Result/Option types, and typed npm interop.

> [!WARNING]
> **Floe is experimental.** The language is pre-1.0, under active development, and should not be used in production. Expect bugs, rough edges, and breaking changes to the syntax, compiler output, and public APIs between releases. Pin your version and read the [CHANGELOG](CHANGELOG.md) before upgrading.

File builds use a single checked Oxc TypeScript/TSX target by default
(`--backend oxc` is also accepted; there is no legacy backend). Native Floe
checking defines exports, and embedded TSRS checks generated bodies and emits
the authoritative declarations. Builds include source maps; plugins and watch
use the same checked target. See the [CLI reference](docs/site/src/content/docs/docs/reference/cli.md).

Use `if` / `else` expressions for boolean choices and `match` for patterns:

```floe
let label = if age < 13 {
  "child"
} else if age < 18 {
  "teen"
} else {
  "adult"
}
```

Conditions must be boolean; braced branches and a final `else` are required.

```floe
import trusted { useState } from "react"

type User = {
  name: string,
  role: string,
  active: boolean,
}

type Status =
  | Loading
  | Failed(string)
  | Ready(Array<User>)

export let Dashboard() -> JSX.Element = {
  let (status, setStatus) = useState<Status>(Loading)

  status |> match {
    Loading -> <Spinner />,
    Failed(msg) -> <Alert message={msg} />,
    Ready(users) -> {
      let active = users
        |> filter(.active)
        |> sortBy(.name)

      <div>
        <h2>{active |> length} active</h2>
        {active |> map((u) ->
          <Card key={u.name} title={u.name} badge={u.role} />
        )}
      </div>
    },
  }
}
```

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

## Links

- [Website](https://floe-lang.dev)
- [Documentation](https://floe-lang.dev/docs/)
- [Playground](https://floe-lang.dev/playground/)
- [Changelog](CHANGELOG.md)
