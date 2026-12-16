import {
  compileModule,
  findProjectRoot,
  type FloeOptions,
} from "@floeorg/core";
import { existsSync } from "node:fs";
import { dirname, resolve } from "node:path";
import type { Plugin } from "esbuild";

export type { FloeOptions };

const JS_TS_EXTENSIONS = [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"] as const;

/**
 * esbuild plugin for Floe.
 *
 * Resolves relative Floe imports and watches their dependency closure.
 *
 * Works under wrangler, Bun's bundler, tsup, electron-forge, and raw esbuild —
 * any bundler that accepts an esbuild plugin.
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
  return {
    name: "floe",
    setup(build) {
      const rootCache = new Map<string, string>();
      const findRoot = (flFile: string): string => {
        const key = dirname(flFile);
        const cached = rootCache.get(key);
        if (cached !== undefined) return cached;
        const found = findProjectRoot(key);
        rootCache.set(key, found);
        return found;
      };

      build.onResolve({ filter: /^\.\.?\// }, (args) => {
        const basePath = resolve(args.resolveDir, args.path);

        if (basePath.endsWith(".fl") && existsSync(basePath)) {
          return { path: basePath };
        }

        // Floe-native modules don't have `.ts` siblings — prefer `.fl` only
        // when no conventional extension matches, so mixed projects with
        // handwritten `.ts` keep working.
        if (!basePath.endsWith(".fl")) {
          for (const ext of JS_TS_EXTENSIONS) {
            if (existsSync(basePath + ext)) return;
          }
          const flPath = basePath + ".fl";
          if (existsSync(flPath)) return { path: flPath };
        }
      });

      build.onLoad({ filter: /\.fl$/ }, async (args) => {
        const { code, dependencies } = await compileModule(args.path, findRoot(args.path), options);
        return { contents: code, loader: "tsx", resolveDir: dirname(args.path), watchFiles: dependencies };
      });
    },
  };
}
