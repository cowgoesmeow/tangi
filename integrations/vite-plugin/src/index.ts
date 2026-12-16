import { compileModule, findProjectRoot, type FloeOptions } from "@floeorg/core";
import { lstatSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { isAbsolute, join, resolve, sep } from "node:path";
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

// A tarball may retain its development condition but ship only dist.
// Only opt into that condition for links outside the package manager store.
function linked(source: string, importer: string): boolean {
  if (!isAbsolute(importer) || !/^(?:@[\w.-]+\/)?[\w-][\w.-]*(?:\/|$)/.test(source)) return false;
  const name = source.split("/").slice(0, source.startsWith("@") ? 2 : 1).join("/");
  for (const dir of createRequire(importer).resolve.paths(name) ?? []) {
    const path = join(dir, name);
    const stat = lstatSync(path, { throwIfNoEntry: false });
    if (stat) return stat.isSymbolicLink() && !realpathSync(path).split(sep).includes("node_modules");
  }
  return false;
}

/** Compile Floe modules on demand, using Vite's root rather than process.cwd(). */
export default function floe(options: FloeOptions = {}): vite.Plugin {
  let projectRoot: string;
  let resolveLinked: ReturnType<vite.ResolvedConfig["createResolver"]>;
  const dependencies = new Map<string, Set<string>>();
  const resolutions = new Map<string, Record<string, string>>();
  const failed = new Set<string>();

  return {
    name: "@floeorg/vite-plugin",
    enforce: "pre",

    configResolved(config) {
      resolveLinked = config.createResolver({ conditions: ["floe", ...config.resolve.conditions] });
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
      resolutions.clear();
      failed.clear();
    },

    async resolveId(source, importer) {
      if (!importer) return null;
      const filename = sourceFile(importer);
      if (!filename) return linked(source, importer) ? resolveLinked(source, importer) : null;
      if (!Object.hasOwn(resolutions.get(filename) ?? {}, source)) return null;
      const target = resolutions.get(filename)?.[source];
      if (!target) return null;
      // Delegate source targets back to Vite so aliases, realpaths, queries and
      // other plugins retain their normal resolution semantics.
      return this.resolve(target, importer, { skipSelf: true });
    },

    async load(id) {
      const filename = sourceFile(id);
      if (!filename) return null;
      // Failed first loads have no compiler metadata yet, but their source must
      // remain watched so fixing a diagnostic can recover without a restart.
      this.addWatchFile(filename);
      try {
        const compiled = await compileModule(filename, projectRoot, { ...options, root: projectRoot });
        const files = new Set(compiled.dependencies);
        resolutions.set(filename, compiled.resolutions);
        dependencies.set(filename, files);
        for (const dependency of files) this.addWatchFile(dependency);
        failed.delete(filename);
        // Keep compilation and TSX lowering in separate hooks so Vite composes
        // the compiler's Floe map with the transformer's JavaScript map.
        return { code: compiled.code, map: compiled.map };
      } catch (error) {
        failed.add(filename);
        resolutions.delete(filename);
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
        failed.add(filename);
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
          server.moduleGraph.invalidateModule(module);
        }
      }
      // A first-load failure cannot report dependencies. Retry it on the next
      // watched edit rather than caching the failure until the source changes.
      for (const filename of failed) {
        for (const module of server.moduleGraph.getModulesByFile(filename) ?? []) {
          server.moduleGraph.invalidateModule(module);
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
