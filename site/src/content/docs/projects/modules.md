---
title: Modules and packages
---

## Start a project

`tangi init ice-log` creates a standalone project. Preview a library layout with `tangi init --template library --dry-run ice-lib`. Use `--workspace` inside a Bun workspace to leave dependency installation to the root.

Keep source under `src/` and run the CLI from the package directory. For example, put this module in `src/ice.tg`:

```tangi title="ice.tg"
export fn frozen(celsius: number): boolean {
    celsius < 0
}
```

```ts title="ice.ts"
export function frozen(celsius: number): boolean {
  return celsius < 0;
}
```

The TypeScript alternative shows the same API. Save only `ice.tg` for this project. A sibling Tangi file can use `import { frozen } from "./ice"`. A consumer calling `frozen(-1)` gets `true`. Private bindings stay inside the module.

## Package imports

After [setting up package imports](/start/#package-imports), run `bun run build`. In this project, use `import { frozen } from "#tangi/ice"`. Other packages use your public exports instead.

## TypeScript output

`tangi build src/ --emit ts --out-dir .tangi` mirrors the source path under `.tangi/`. Look for `.tangi/src/ice.ts`, the `.d.tg.ts` declaration and a source map. JSX produces `.tsx`. Ignore `.tangi/` in version control and rebuild after changing a source. This output supports source-based tools such as Vite. `.tangi/` also holds compiler caches. Neither belongs in your deployment.

### Generate a sibling tree for TypeScript

If your package already builds TypeScript, you can replace a script that lists individual Tangi files, captures stdout and rewrites paths. Put this in `package.json`:

```json
{
  "tangi": { "source": "src/tangi", "rootDir": "src/tangi", "outDir": "src/generated" },
  "scripts": { "generate": "tangi build" }
}
```

Run `bun run generate` before your TypeScript build, or `tangi watch` during development. From `src/index.ts`, import `./generated/orders` for `src/tangi/orders.tg`. The compiler preserves subdirectories, writes declarations and source maps, and removes its obsolete outputs on rebuild. Keep the output manifest and ignore `src/generated/` in version control. Start with an empty directory when replacing an older generator. `--root-dir` overrides `tangi.rootDir` without changing the input selection.

## Deployable ESM

In the starter or after [setting up package imports](/start/#package-imports), build JavaScript, declarations and source maps. Run the module without a TypeScript loader:

```sh
tangi build
node --input-type=module -e 'import { frozen } from "#tangi/ice"; console.log(frozen(-1))'
```

This prints `true`. JavaScript output uses the input directory as its default root. Use `--root-dir` when you need to preserve another directory layout. External dependencies still need to be installed in the target application.

### Choose who owns local dependencies

The default `--dependencies preserve` leaves imported host TypeScript and JavaScript in the application's graph rather than copying them into Tangi output. This keeps shared classes and singleton state shared. The host runtime or bundler must still load those files; `dist/` alone is not a standalone artifact for a mixed project.

For standalone JavaScript output that includes reachable local host modules, use:

```sh
tangi build src/ --emit js --dependencies emit --root-dir . --out-dir dist
```

With this root, `src/ice.tg` emits to `dist/src/ice.js`; update the consuming import or package mapping to that layout. Keep every local dependency inside the selected root. The package setting `"tangi": { "dependencies": "emit" }` makes this choice persistent; the command-line flag overrides it. Neither mode bundles npm packages or dynamically selected assets. Choose one graph for each deployment: do not load both a copied class and its original host module.

Deploy the entry point, `package.json`, built output and runtime dependencies together. Test that copy outside the workspace so local links cannot hide missing packages. If Node reports `ERR_PACKAGE_IMPORT_NOT_DEFINED`, inspect the manifest nearest the caller. For a missing file, compare `tangi doctor` with the import target and rebuild without output overrides.

See [TypeScript integration](/projects/interop/) for bundler projects.
