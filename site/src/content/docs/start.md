---
title: Get started
---

Want to try one file? [Install the Tangi extension](/projects/editor/), open a `.tg` file in a trusted window and start typing. The editor can check and build it without a separate CLI install on supported systems.

For a complete project, follow the steps below to count warm readings in a Tangi module and call it from TypeScript. You’ll use Bun to run the example.

Already using Tangi? [See what's new in 0.50](/releases/#v0.50.0) or [upgrade a form from 0.49](/language/dispatch/#upgrade-a-form-from-049).

## Install the compiler

Use [mise](https://mise.jdx.dev/getting-started.html) to pin Tangi for this project and [Bun](https://bun.sh/) to run the example. The pin lets teammates rebuild the same JavaScript even when a newer compiler is available. You can also [download the compiler and checksums](https://github.com/cowgoesmeow/tangi/releases/tag/v0.50.0) for Linux x64 and ARM64 (glibc) or Windows x64.

```sh
mise exec github:cowgoesmeow/tangi@0.50.0 -- tangi init ice-log
cd ice-log
mise use github:cowgoesmeow/tangi@0.50.0
mise exec -- tangi --version
bun install
```

Expect `tangi 0.50.0`. If you installed the standalone binary, run `tangi init ice-log`, enter `ice-log` and run `bun install`. Use `tangi` directly instead of `mise exec -- tangi`.

Commit `mise.toml` so teammates can run `mise install`. With mise activated you can omit `mise exec --`. If a published pin is missing from mise’s mirror, use `MISE_USE_VERSIONS_HOST=false mise install` to query GitHub directly. Do not bypass checksums or switch to `latest`. In PowerShell, set `$env:MISE_USE_VERSIONS_HOST = 'false'` first.
Run `tangi upgrade --check` (or `:TangiCheckUpdates` in Neovim) to compare your compiler with the signed stable release. With Node 22+ and system tar, `tangi upgrade` installs a newer version side by side and prints its path. Try that executable before updating a team pin. The command doesn’t replace your shell’s compiler, edit mise settings or upgrade the editor extension.

### Run one file

For a quick experiment, save this as `reading.tg` in a scratch directory:

```tangi title="reading.tg"
export fn aboveFreezing(degrees: number): boolean { degrees > 0 }
```

```ts title="reading.ts"
export function aboveFreezing(degrees: number): boolean {
  return degrees > 0;
}
```

To see why that distinction matters, call the predicate from a consumer. Two of these three samples are above freezing; zero is the boundary, not a warm reading.

```ts title="main.ts"
import { aboveFreezing } from "#tangi/reading";
console.log([0, 1, 2].filter(aboveFreezing).length);
```

Run `tangi run reading.tg` with Bun, or `tangi run reading.tg --host node` with Node. Running a module evaluates its top-level statements; exporting a function alone doesn’t call it. Try changing `degrees > 0` to `"yes"`. The return type catches the mistake before the runtime starts. Run `tangi explain E001` for advice on which side of the mismatch to change. Restore the comparison before continuing.

### Use from source

To work on the compiler itself, check out [the 0.50.0 source](https://github.com/cowgoesmeow/tangi/tree/v0.50.0). Run `bun install --frozen-lockfile` and `cargo build --locked --release -p tangi`. Add `target/release` to `PATH` or select its executable in your editor.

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
