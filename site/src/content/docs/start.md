---
title: Get started
---

Count warm readings in Floe and call the result from TypeScript. You’ll add a module to a starter project and call it from Bun. Already using Floe? [Upgrade your project](#upgrade).

## Install the compiler

This experimental [independent fork](/why/) publishes binaries, not source. Pin the compiler because syntax and output can change before 1.0.

Install [mise](https://mise.jdx.dev/getting-started.html) and [Bun](https://bun.sh/) first. The [release downloads](https://github.com/cowgoesmeow/floe-releases/releases/tag/v0.38.0-privfloe.1) support Linux x64 and ARM64 with glibc, and Windows x64.

```sh
mise exec github:cowgoesmeow/floe-releases@0.38.0-privfloe.1 -- floe init ice-log
cd ice-log
mise use github:cowgoesmeow/floe-releases@0.38.0-privfloe.1
mise exec -- floe --version
bun install
```

Expect `floe 0.38.0-privfloe.1`. Commit `mise.toml` so teammates can run `mise install`. With mise activated you can omit `mise exec --` throughout these guides. The [editor extension](/projects/editor/) can use this project pin or install its own verified compiler for editor features.

If a newly published pin is missing from mise’s version mirror, run `MISE_USE_VERSIONS_HOST=false mise install` to query GitHub directly. Keep the exact pin and checksum checks; do not switch to `latest`. In PowerShell, set `$env:MISE_USE_VERSIONS_HOST = 'false'` for that shell first.

## Package imports

The starter uses JavaScript and declarations for Node and Bun. Import your own modules by name, without depending on where the compiler puts them.

Standalone and library starters configure `#floe/*` automatically. For an existing ESM package with `"type": "module"`, run `floe add imports --dry-run` in that package, check `floe.outDir` in `package.json` (defaults to `dist/`), then run `floe add imports`. Both `floe watch` and `floe build` use those settings. React and TanStack projects use direct `.fl` imports instead.

## Count warm readings

Save this as `src/ice.fl`. The pipe passes the readings to `Array.count`, which counts matches without creating another array. A reading of zero doesn't count.

```floe title="ice.fl"
export fn aboveZero(xs: Array<number>): number {
    xs |> Array.count((x) => x > 0)
}
```

```ts title="ice.ts"
export function aboveZero(xs: number[]): number {
  return xs.filter((x) => x > 0).length;
}
```

The TypeScript tab shows the same function written by hand. Save only `src/ice.fl` for this build.

```sh
mise exec -- floe fmt src/ice.fl
mise exec -- floe check src
bun run build
```

The formatter writes in place. Checking reports type errors without emitting files. The build makes `src/ice.fl` available as `#floe/ice`.

## Call it from TypeScript

Create `main.ts` at the project root:

```ts title="main.ts"
import { aboveZero } from "#floe/ice";

console.log(aboveZero([-3, 2, 0, 7]));
```

Run `bun main.ts`. It prints `2`. Bun resolves the package import to JavaScript; your application doesn't load the compiler. Change `>` to `>=`, rebuild and the count becomes `3`. To rebuild on save, leave `floe watch src --emit js --out-dir dist` running in another terminal.

Next: [build a readings CLI](/tutorials/readings/), take the [language tour](/language/tour/) or [build JavaScript for Node](/projects/modules/#deployable-esm).

## Upgrade

### Upgrade from 0.37

Update the CLI and editor together. Start with a caller that used to store a promise inside a Result. In 0.38, `result.map(load)` lets the next step work with the loaded value. If you meant to hand the unfinished work to someone else, construct `Ok(promise)` explicitly.

Try one comparison with your own inputs. Both implementations run the same `main.ts`. In a fresh `floe init` project, save the Floe file under `src/`, copy any `boundary.ts` into the same directory and put `main.ts` at the root. Run `bun install`, `bun run build` and `bun main.ts`. To compare, save the alternative TypeScript file at the root and change the import from `#floe/name` to `./name.ts`.

- [Keep a chain or use local bindings?](/language/errors/#chain-sync-and-async-transformations) Follow a payment through async calls, skip work on a miss and [propagate distinct failures](/language/errors/#preserve-different-failure-reasons) with `.await?`.
- [Name just the fields you need](/language/tour/#name-the-inputs-you-use) and [choose an index](/language/data/#index-a-delivery-by-sku) when duplicates or zero stock matter.
- [Check a request](/projects/interop/#check-a-request-before-sending-it) against an imported API, retain [generic lookups](/projects/interop/#use-imported-rows-in-a-generic-lookup) and [distinguish missing from null](/projects/interop/#keep-absence-and-null-separate).
- [Run both watchers](/projects/editor/#check-and-test-while-editing) to catch type errors and behavioral failures. Use [the CLI diagnostics](/reference/cli/#daily-commands) to find the original source location.

Rebuild package producers before their consumers. Imported fields and enum payloads now get stricter checks. For rollback, restore the 0.37.0-privfloe.1 compiler, editor 0.37.1, sources, lockfile and previous artifacts together.

### Upgrade from 0.36

Update the project pin and editor together. **Do not rerun `migrate --from-035`.** It is for the original pre-0.36 sources only. Run `floe check`, rebuild each producer and typecheck its TypeScript callers.

- `JSON.stringify(value)` can return `None` for a top-level function or missing value. Match the result or choose a fallback. Cyclic objects still throw. Parsing remains separate from schema validation.
- `RegExp.exec` returns `None` if nothing matched. In a match, handle each capture as an Option. An empty string is present. Use `Option.values` only if the original group numbers do not matter.
- Replace `Option.map(f) |> Option.flatten` with `Option.flatMap(f)`. If two kinds of absence have different meanings, name them with an enum. Result collection operations skip holes in sparse JavaScript arrays.
- Use `Set.fromArray` for unique values and `Map.fromArray` for key/value pairs. A bare name cannot communicate which collection to construct.

To roll back, restore the previous application output first, then the 0.36.0-privfloe.2 compiler, lockfile, editor 0.36.101 and matching sources. Rebuild and compare the public API before switching traffic.

### Upgrade from 0.35

Save the original sources, lockfile, compiler and generated package before switching to the version above. On a clean branch, preview `floe migrate --from-035 --dry-run src`. Resolve ambiguous owners, run `floe migrate --from-035 src` **once** on the original files, then run `floe fmt src`, `floe check src` and `floe build src`. A second pass could turn a structural alias into a nominal record. Repeat for each package, rebuild dependents in order and restart the editor.

Use [structs, enums and methods](/language/data/) for data with a named identity. Review bare calls to imported methods and qualify them with the owner. Use an explicit package entry module and expose only public bindings. To roll back, restore the original sources and toolchain together, remove the candidate output and rebuild dependents.

### Upgrade from 0.34

0.35 changes absence: only undefined denotes `None`. Null is a present singleton,
written `T | null`; `Some(null)` remains present. Audit explicit null inputs,
old null-as-absence tests, Option callbacks and clear operations. Required nullable
TypeScript values stay nullable, while optional nullable reads become
`Option<T | null>`, not implicit `Settable<T>`.

Use `Option.fromNullable` where null should deliberately mean absence and
`Option.toNullable` at null-only destinations. Do not normalize patch values:
`Clear` and `Unchanged` have different meanings. See the [migration example](/tutorials/migration/#preserve-or-collapse-null-deliberately).

Upgrade the compiler, package, generated helpers, declarations and callers together.
Check strict TypeScript callers with `exactOptionalPropertyTypes` and
`noUncheckedIndexedAccess`, including omitted keys and argument positions.
Review API changes before refreshing snapshots. To roll back, restore the 0.34
compiler, editor, package, helpers, application, lockfile and previous snapshot
together; do not combine new declarations with old output.

### Upgrade from 0.33

Save the current compiler pin, lockfile, extension and built application. Install the version above and restart the language server. Run `floe check`, rebuild and check your TypeScript callers against the new declarations. No source migration is required for valid calls.

If a call now reports a missing field on an imported record intersection, supply every required field from both records. For dictionaries use `Record.get` and handle missing keys. See [what crosses directly](/projects/interop/#what-crosses-directly) before replacing an SDK adapter.

To roll back, restore the previous application, lockfile, compiler and editor together. Rebuild with 0.33 and repeat the same downstream checks.

### Upgrade from 0.32

Keep your current pin, lockfile and working build. Install the current pin above, restart the language server and run `floe check`. A constructor such as `Ready(n)` must belong to the type you match. If you already extracted the number, match it directly or move the match to the original union. Adding `_` does not fix a mismatched constructor.

Rebuild and run your TypeScript checks. Overlapping boolean patterns now compile without TypeScript's disjoint-literal error. If your module also uses `Record.get`, an imported `enabled?: boolean | undefined` keeps its `Option<boolean>` type. `false` is still present.

To roll back, restore the previous compiler, editor, lockfile and application output together. No project layout change is required.

### Upgrade from 0.31

Keep the previous mise pin and lockfile, then update the compiler and editor together. Run `floe check` before building. Numeric ranges require numbers: parse a textual input before matching it. Regenerate helpers and declarations and run your TypeScript checks. For libraries, run `floe doctor --package` to catch missing ESM values and unpublished dependency files.

The new [sibling TypeScript layout](/projects/modules/#generate-a-sibling-tree-for-typescript) is optional. Before rolling back, remove `floe.rootDir` and pass the same path via `--root-dir` to 0.31. Restore your previous pin and lockfile and rebuild.

### Upgrade from 0.27 or a 1.0 preview

The 1.0 previews have been retired. Replace any preview pin explicitly. If you installed a 1.x editor preview, [install the 0.38 extension](/projects/editor/) manually because its version is lower.

Keep your previous application artifact, lockfile, compiler and editor together. Change only the Floe pin to `0.38.0-privfloe.1`, run `mise install`, and refresh the pin in your lockfile with `mise lock github:cowgoesmeow/floe-releases@0.38.0-privfloe.1`. Rebuild the producer, typecheck downstream callers and restart the language server. On rollback, restore the previous application before rebuilding with the old pin.

Apply the 0.35 declaration migration below before checking. Rebuild even if the source hasn’t changed: RC1 could misgroup a `match` inside a larger expression or drop part of a shorthand predicate. Check these cases if the new compiler reports an error:

- Indexing an array of optional values cannot distinguish a missing element from a stored `None`. Wrap each value in a record before indexing.
- For a TypeScript tuple with a rest element, expose a fixed tuple or a homogeneous array through a typed wrapper.
- Propagate errors with `?` in the enclosing function before entering a shorthand callback.

### Upgrade from 0.26 or 0.25

Use the 0.38 pin above, run `mise install`, and refresh only Floe in an existing mise lockfile with `mise lock github:cowgoesmeow/floe-releases@0.38.0-privfloe.1`. Rebuild and test your TypeScript callers. Apply the 0.35 declaration migration below before checking. If you use [toNullable](/projects/interop/#returning-null-to-typescript), rebuild the producer before upgrading its callers. Keep native binaries beside their CommonJS loaders.

Install the matching [editor extension](/projects/editor/) and restart the language server. Roll back your source, compiler pin, lockfile, package mappings, editor and deployable output together. For 0.25, disable the fork extension; there was no VSIX.

The [migration cookbook](/tutorials/cookbook/) and [backend tutorial](/tutorials/backend/) compare complete implementations and exercise failures as well as successful calls.

### Upgrade from 0.22, 0.23 or 0.24

Use the 0.38 pin above in your project and run `mise install`. If you track a lockfile, refresh just Floe with `mise lock github:cowgoesmeow/floe-releases@0.38.0-privfloe.1`. Restart your language server, rebuild and check your TypeScript callers. Apply the 0.35 declaration migration before checking.

Keep the previous manifest, scripts, lockfile and deployment together. Restore them with the compiler on rollback: 0.24 has no `floe add imports` command.

If rolling back to before 0.24 and your TypeScript callers use the [variant helpers](/projects/interop/#consume-tagged-results), roll them back together with the compiler. Versions before 0.24 do not export `Variant` or `assertNever`.

Coming from 0.22? A partial application can report a callback error where you define it. When the array is missing, give the predicate an input type: `Array.count(_, (x: number) => x > 0)`.

### Upgrade from 0.21 and earlier

Version 0.22 changes source syntax. Keep your previous source revision, compiler pin, lockfile and built application together for rollback. With Node and TypeScript installed in the consuming project, run `floe api snapshot --output public-api.json` before changing compilers.

```sh
mise use github:cowgoesmeow/floe-releases@0.38.0-privfloe.1
mise exec -- floe --version
```

If you use a mise lockfile, refresh only this tool with `mise lock github:cowgoesmeow/floe-releases@0.38.0-privfloe.1`. Restart your editor's language server. On a clean branch, preview the migration before writing changes. Replace `src` with your Floe source directory.

```sh
floe check src --fix --dry-run
floe check src --fix
```

Review the changes before rebuilding. Named functions change from `let name(params) -> Return = { body }` to `fn name(params): Return { body }`. Return annotations remain optional. Check exported, async and generic functions as well as methods.

Use `const` for immutable bindings, including tuple destructuring. Reserve `let` for mutable locals inside function bodies; parameters, fields and array elements cannot be reassigned. Closures change from `(x) -> expression` to `(x) => expression`, including zero-argument and async closures. Match arms and function types still use `->`: do not replace every arrow.

The [language tour](/language/tour/#functions-and-bindings) shows the current forms. `floe fmt` is not a legacy-syntax converter: update source before formatting and checking. No manifest migration is required.

Rebuild generated output, then run `floe api check public-api.json` and your downstream tests. API checks compare declarations, not behavior. If a check fails, restore the previous sources, application output, compiler pin and lockfile together.

### Earlier upgrades

Coming from 0.15 or older? Rebuild generated JavaScript and TypeScript even if your source hasn't changed: a piped condition such as `current |> Option.unwrapOr(false)` could previously return the boolean instead of the selected branch's value.

If you're coming from 0.13, also close any unterminated strings with an unescaped quote and review [grouped expressions and tuples](/language/data/#grouping-and-tuples).

Upgrading from 0.12? Rebuild record definitions and their callers together. Omitting a defaulted field can now load the module that defines it. Check [runtime dependencies](/reference/cli/#project-changes) before deploying.

Upgrading from 0.11? `Array.from` now requires an array. See [converting strings and iterables](/language/data/#converting-strings-and-iterables) before rebuilding.
