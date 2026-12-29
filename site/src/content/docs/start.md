---
title: Get started
---

Count warm readings in Tangi and call the result from TypeScript. You’ll add a module to a starter project and call it from Bun. Already using Tangi? [Upgrade your project](#upgrade).

## Install the compiler

Tangi 0.39.0 follows Floe `0.38.0-privfloe.1` and is not published yet. Do not install an archived Floe binary and expect Tangi commands to work.

### Use from source

Source is private at `cowgoesmeow/tangi`; repository access is required. In an authorized checkout with Rust, Bun and the platform build prerequisites installed:

```sh
bun install --frozen-lockfile
cargo build --locked --release -p tangi
export PATH="$PWD/target/release:$PATH"
tangi --version
tangi init ice-log
cd ice-log
bun install
```

Expect `tangi 0.39.0`. Keep the absolute binary path available in later shells, or configure your editor's `tangi.serverPath`. On Windows, add `target/release` to `PATH` using PowerShell instead of `export`. Until publication, omit the tutorials' `mise exec --` prefix and use this compiler directly.

### Install after publication

Once the [release and checksums](https://github.com/cowgoesmeow/tangi-releases/releases/tag/v0.39.0) exist, install [mise](https://mise.jdx.dev/getting-started.html) and [Bun](https://bun.sh/), then pin the compiler:

```sh
mise exec github:cowgoesmeow/tangi-releases@0.39.0 -- tangi init ice-log
cd ice-log
mise use github:cowgoesmeow/tangi-releases@0.39.0
mise exec -- tangi --version
bun install
```

Commit `mise.toml` so teammates can run `mise install`. With mise activated you can omit `mise exec --`. If a published pin is missing from mise’s mirror, use `MISE_USE_VERSIONS_HOST=false mise install` to query GitHub directly. Do not bypass checksums or switch to `latest`. In PowerShell, set `$env:MISE_USE_VERSIONS_HOST = 'false'` first.

## Package imports

The starter uses JavaScript and declarations for Node and Bun. Import your own modules by name, without depending on where the compiler puts them.

Standalone and library starters configure `#tangi/*` automatically. For an existing ESM package with `"type": "module"`, run `tangi add imports --dry-run` in that package, check `tangi.outDir` in `package.json` (defaults to `dist/`), then run `tangi add imports`. Both `tangi watch` and `tangi build` use those settings. React and TanStack projects use direct `.tg` imports instead.

## Count warm readings

Save this as `src/ice.tg`. The pipe passes the readings to `Array.count`, which counts matches without creating another array. A reading of zero doesn't count.

```tangi title="ice.tg"
export fn aboveZero(xs: Array<number>): number {
    xs |> Array.count((x) => x > 0)
}
```

```ts title="ice.ts"
export function aboveZero(xs: number[]): number {
  return xs.filter((x) => x > 0).length;
}
```

The TypeScript tab shows the same function written by hand. Save only `src/ice.tg` for this build.

```sh
mise exec -- tangi fmt src/ice.tg
mise exec -- tangi check src
bun run build
```

The formatter writes in place. Checking reports type errors without emitting files. The build makes `src/ice.tg` available as `#tangi/ice`.

## Call it from TypeScript

Create `main.ts` at the project root:

```ts title="main.ts"
import { aboveZero } from "#tangi/ice";

console.log(aboveZero([-3, 2, 0, 7]));
```

Run `bun main.ts`. It prints `2`. Bun resolves the package import to JavaScript; your application doesn't load the compiler. Change `>` to `>=`, rebuild and the count becomes `3`. To rebuild on save, leave `tangi watch src --emit js --out-dir dist` running in another terminal.

Next: [build a readings CLI](/tutorials/readings/), take the [language tour](/language/tour/) or [build JavaScript for Node](/projects/modules/#deployable-esm).

## Upgrade

### Upgrade from Floe 0.38

Keep the previous Floe `0.38.0-privfloe.1` compiler, editor, source, lockfile and deployed artifact together. Tangi 0.39.0 changes the toolchain identity, not just the executable name.

1. Rename `.fl` source files to `.tg` and `floe.jsonc` to `tangi.jsonc`. Change `floe` commands to `tangi`.
2. Update package configuration from `floe` to `tangi`, package imports from `#floe/*` to `#tangi/*`, npm integrations from `@floeorg/*` to `@tangilang/*`, and `FLOE_*` environment variables to `TANGI_*`. Review scripts, CI, bundler configuration and TypeScript callers, not just source.
3. Regenerate output with the new compiler. `.tangi/` replaces `.floe/`; do not mix generated helpers or declarations from the two toolchains.
4. Disable the old Floe editor extension and use the [Tangi editor setup](/projects/editor/). Restart the language server.
5. Run `tangi fmt --check src/`, `tangi check src/`, rebuild producers before consumers and run your existing TypeScript checks and application tests. Exercise failures as well as successes.

Until publication, use the authorized source build above. After publication, replace the Floe mise entry with `github:cowgoesmeow/tangi-releases@0.39.0` and refresh only that tool in the lockfile. Do not point the old Floe release repository at a Tangi version.

For rollback, restore the complete previous artifact first, then its Floe source, compiler pin, editor, configuration and lockfile. A renamed source tree with an old compiler is not a rollback.

### Earlier Floe versions

The [release history](/releases/) preserves actual Floe tags and links to the [Floe archive](https://github.com/cowgoesmeow/floe-releases/releases). Those binaries use Floe names and `.fl` files, not the Tangi commands shown here.

Resolve older version-specific migrations with the matching Floe toolchain before renaming. Preview the pre-0.36 declaration migration on original source only; never run it twice on already-migrated declarations. Preserve the previous source and deployable artifact before changing syntax, absence handling or package boundaries.

For a small migration, [move one TypeScript module](/tutorials/migration/), compare generated declarations and run the same consumer cases. The [cookbook](/tutorials/cookbook/) and [backend tutorial](/tutorials/backend/) include failure handling and rollback.
