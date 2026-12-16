import { compileModule, findProjectRoot, type FloeOptions } from "@floeorg/core";
import { resolve } from "node:path";
import * as vite from "vite";

export type { FloeOptions };

function sourceFile(id: string): string | undefined {
  const [filename, query] = id.split("?", 2);
  if (!filename.endsWith(".fl")) return;
  // Asset requests belong to Vite, not the Floe compiler.
  const params = new URLSearchParams(query);
  if (params.has("raw") || params.has("url")) return;
  return filename;
}

/** Compile Floe modules on demand, using Vite's root rather than process.cwd(). */
export default function floe(options: FloeOptions = {}): vite.Plugin {
  let projectRoot: string;
  const dependencies = new Map<string, Set<string>>();

  return {
    name: "@floeorg/vite-plugin",
    enforce: "pre",

    configResolved(config) {
      projectRoot = options.root
        ? resolve(config.root, options.root)
        : findProjectRoot(config.root);
    },

    config(config) {
      const existing = config.resolve?.extensions ?? [".mjs", ".js", ".mts", ".ts", ".jsx", ".tsx", ".json"];
      return { resolve: { extensions: existing.includes(".fl") ? existing : [...existing, ".fl"] } };
    },

    buildStart() {
      dependencies.clear();
    },

    async load(id) {
      const filename = sourceFile(id);
      if (!filename) return null;
      try {
        const compiled = await compileModule(filename, projectRoot, { ...options, root: projectRoot });
        const files = new Set(compiled.dependencies);
        dependencies.set(filename, files);
        for (const dependency of files) this.addWatchFile(dependency);
        // Keep compilation and TSX lowering in separate hooks so Vite composes
        // the compiler's Floe map with the transformer's JavaScript map.
        return { code: compiled.code, map: compiled.map };
      } catch (error) {
        this.error({
          id: filename,
          message: `Floe compilation failed for ${filename}:\n${error instanceof Error ? error.message : String(error)}`,
        });
      }
    },

    async transform(code, id) {
      const filename = sourceFile(id);
      if (!filename) return null;
      try {
        const result = await transformTsx(code, filename);
        // Vite 8 must not infer the output language from the .fl extension.
        return { code: result.code, map: result.map, moduleType: "js" as const };
      } catch (error) {
        this.error({
          id: filename,
          message: `Floe TSX transform failed for ${filename}:\n${error instanceof Error ? error.message : String(error)}`,
        });
      }
    },

    handleHotUpdate({ file, modules, server }) {
      const affected = new Set(modules);
      for (const [filename, files] of dependencies) {
        if (filename !== file && !files.has(file)) continue;
        for (const module of server.moduleGraph.getModulesByFile(filename) ?? []) {
          affected.add(module);
        }
      }
      return [...affected];
    },
  };
}

// Namespace lookup keeps the same package usable with Vite 5–8: Vite 8
// replaces esbuild with Oxc, while earlier releases expose only esbuild.
async function transformTsx(code: string, id: string) {
  const transformers = vite as unknown as {
    transformWithOxc?: (code: string, filename: string, options: object) => Promise<vite.TransformResult>;
    transformWithEsbuild?: (code: string, filename: string, options: object) => Promise<vite.TransformResult>;
  };
  if (transformers.transformWithOxc) {
    return transformers.transformWithOxc(code, `${id}.tsx`, {
      lang: "tsx",
      sourcemap: true,
      jsx: { runtime: "automatic" },
    });
  }
  if (transformers.transformWithEsbuild) {
    return transformers.transformWithEsbuild(code, `${id}.tsx`, {
      loader: "tsx",
      sourcemap: true,
      jsx: "automatic",
    });
  }
  throw new Error("Floe requires Vite 5 or later (no TSX transformer found).");
}
