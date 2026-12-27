---
title: Modules and packages
---

## Start a project

`floe init ice-log` creates a standalone project. Preview a library layout with `floe init --template library --dry-run ice-lib`. Use `--workspace` inside a Bun workspace to leave dependency installation to the root.

Keep source under `src/` and run the CLI from the package directory. For example, put this module in `src/ice.fl`:

```floe title="ice.fl"
export fn frozen(celsius: number): boolean {
    celsius < 0
}
```

```ts title="ice.ts"
export function frozen(celsius: number): boolean {
  return celsius < 0;
}
```

The TypeScript alternative shows the same API. Save only `ice.fl` for this project. A sibling Floe file can use `import { frozen } from "./ice"`. A consumer calling `frozen(-1)` gets `true`. Private bindings stay inside the module.

## Package imports

After [setting up package imports](/start/#package-imports), run `bun run build`. In this project, use `import { frozen } from "#floe/ice"`. Other packages use your public exports instead.

## TypeScript output

`floe build src/ --emit ts --out-dir .floe` mirrors the source path under `.floe/`. Look for `.floe/src/ice.ts`, the `.d.fl.ts` declaration and a source map. JSX produces `.tsx`. Ignore `.floe/` in version control and rebuild after changing a source. This output supports source-based tools such as Vite. `.floe/` also holds compiler caches. Neither belongs in your deployment.

### Generate a sibling tree for TypeScript

If your package already builds TypeScript, you can replace a script that lists individual Floe files, captures stdout and rewrites paths. Put this in `package.json`:

```json
{
  "floe": { "source": "src/floe", "rootDir": "src/floe", "outDir": "src/generated" },
  "scripts": { "generate": "floe build" }
}
```

Run `bun run generate` before your TypeScript build, or `floe watch` during development. From `src/index.ts`, import `./generated/orders` for `src/floe/orders.fl`. The compiler preserves subdirectories, writes declarations and source maps, and removes its obsolete outputs on rebuild. Keep the output manifest and ignore `src/generated/` in version control. Start with an empty directory when replacing an older generator. `--root-dir` overrides `floe.rootDir` without changing the input selection.

## Deployable ESM

In the starter or after [setting up package imports](/start/#package-imports), build JavaScript, declarations and source maps. Run the module without a TypeScript loader:

```sh
floe build
node --input-type=module -e 'import { frozen } from "#floe/ice"; console.log(frozen(-1))'
```

This prints `true`. JavaScript output uses the input directory as its default root. Use `--root-dir` when you need to preserve another directory layout. External dependencies still need to be installed in the target application.

Deploy the entry point, `package.json`, built output and runtime dependencies together. Test that copy outside the workspace so local links cannot hide missing packages. If Node reports `ERR_PACKAGE_IMPORT_NOT_DEFINED`, inspect the manifest nearest the caller. For a missing file, compare `floe doctor` with the import target and rebuild without output overrides.

See [TypeScript integration](/projects/interop/) for bundler projects.
