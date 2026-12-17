import {
  createModuleHost,
  findProjectRoot,
  resolveFloeFile,
  type FloeOptions,
} from "@floeorg/core";
import { dirname, resolve } from "node:path";
import type { Plugin } from "esbuild";

export type { FloeOptions };

/**
 * esbuild plugin for Floe.
 *
 * Resolves relative Floe imports and watches their dependency closure.
 *
 * Works with esbuild and wrappers such as tsup.
 * Bun.build() and Bunup require @floeorg/bun-plugin instead.
 *
 * @example
 * ```ts
 * import floe from "@floeorg/esbuild-plugin";
 * import { build } from "esbuild";
 *
 * await build({
 *   entryPoints: ["src/app.ts"],
 *   bundle: true,
 *   plugins: [floe()],
 * });
 * ```
 */
export default function floe(options: FloeOptions = {}): Plugin {
  const root = options.root === undefined ? undefined : resolve(options.root);
  if (root !== undefined) options = { ...options, root };
  return {
    name: "floe",
    setup(build) {
      const { loadModule, close } = createModuleHost();
      build.onDispose(close);
      const resolutions = new Map<string, Record<string, string>>();
      build.onStart(() => { resolutions.clear(); });
      build.onResolve({ filter: /.*/ }, (args) => {
        const imports = resolutions.get(args.importer);
        if (imports && Object.hasOwn(imports, args.path)) return { path: imports[args.path] };
        if (!/^(?:\.{1,2}[/\\]|\/|[A-Za-z]:[/\\])/.test(args.path)) return;
        return resolveFloeFile(resolve(args.resolveDir, args.path));
      });

      build.onLoad({ filter: /\.fl$/ }, async (args) => {
        resolutions.delete(args.path);
        try {
          const result = await loadModule(args.path, root ?? findProjectRoot(dirname(args.path)), options);
          resolutions.set(args.path, result.resolutions);
          return {
            contents: result.code, loader: "tsx", resolveDir: dirname(args.path),
            watchFiles: [args.path, ...result.dependencies],
          };
        } catch (error) {
          return { errors: [{ text: String(error) }], watchFiles: [args.path] };
        }
      });
    },
  };
}
