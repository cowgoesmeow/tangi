import { createModuleHost, findProjectRoot, type TangiOptions } from "@tangilang/core";
import { lstatSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { isAbsolute, join, resolve, sep } from "node:path";
import * as vite from "vite";

export type { TangiOptions };

export interface ViteTangiOptions extends TangiOptions {
  /** Map Vite environment names to configured Tangi environments. */
  environments?: Record<string, string>;
}

interface EnvironmentContext {
  environment?: { name: string; config: { consumer?: string }; moduleGraph: ModuleGraph };
}

interface ModuleGraph {
  getModulesByFile(file: string): Set<vite.EnvironmentModuleNode> | undefined;
  invalidateModule(module: vite.EnvironmentModuleNode): void;
}

interface EnvironmentState {
  dependencies: Map<string, Set<string>>;
  resolutions: Map<string, Record<string, string>>;
  failed: Set<string>;
}

function sourceFile(id: string): string | undefined {
  const [filename, query] = id.split("?", 2);
  if (!filename.endsWith(".tg")) return;
  // Asset requests belong to Vite, not the Tangi compiler.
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

/** Compile Tangi modules on demand, using Vite's root rather than process.cwd(). */
export default function tangi(options: ViteTangiOptions = {}): vite.Plugin {
  const { compileModule, close, invalidate: invalidateHost } = createModuleHost();
  let projectRoot: string;
  let resolveLinked: ReturnType<vite.ResolvedConfig["createResolver"]>;
  const states = new Map<string, EnvironmentState>();
  const environment = (context: unknown, ssr = false) => {
    const current = (context as EnvironmentContext).environment;
    return {
      name: current?.name ?? (ssr ? "ssr" : "client"),
      platform: (ssr || current?.config.consumer === "server" ? "ssr" : "client") as "ssr" | "client",
    };
  };
  let watcher: vite.ViteDevServer["watcher"] | undefined;
  const stateFor = (name: string) => {
    let state = states.get(name);
    if (!state) {
      state = { dependencies: new Map(), resolutions: new Map(), failed: new Set() };
      states.set(name, state);
    }
    return state;
  };
  const invalidate = <Module>(state: EnvironmentState, file: string, graph: {
    getModulesByFile(file: string): Set<Module> | undefined;
    invalidateModule(module: Module): void;
  }, affected: Set<Module>) => {
    const invalidateFile = (filename: string) => {
      for (const module of graph.getModulesByFile(filename) ?? []) {
        graph.invalidateModule(module);
        affected.add(module);
      }
    };
    for (const [filename, files] of state.dependencies) {
      if (filename === file || files.has(file)) invalidateFile(filename);
    }
    // Failed first loads have no dependency metadata; retry on any watched edit.
    for (const filename of state.failed) invalidateFile(filename);
  };

  return {
    closeBundle: close,
    watchChange: invalidateHost,
    name: "@tangilang/vite-plugin",
    enforce: "pre",

    configureServer(server) {
      watcher = server.watcher;
    },

    configResolved(config) {
      // The same plugin instance can be reused for a build after dev closes.
      watcher = undefined;
      resolveLinked = config.createResolver({ conditions: ["tangi", ...config.resolve.conditions] });
      projectRoot = options.root
        ? resolve(config.root, options.root)
        : findProjectRoot(config.root);
    },

    config(config) {
      const existing = config.resolve?.extensions ?? [".mjs", ".js", ".mts", ".ts", ".jsx", ".tsx", ".json"];
      return { resolve: { extensions: existing.includes(".tg") ? existing : [...existing, ".tg"] } };
    },

    buildStart() {
      invalidateHost();
      if (!(this as unknown as EnvironmentContext).environment) {
        states.clear();
        return;
      }
      const state = stateFor(environment(this).name);
      state.dependencies.clear();
      state.resolutions.clear();
      state.failed.clear();
    },

    async resolveId(source, importer, resolveOptions) {
      if (!importer) return null;
      const filename = sourceFile(importer);
      if (!filename) return linked(source, importer) ? resolveLinked(source, importer) : null;
      const { resolutions } = stateFor(environment(this, resolveOptions?.ssr).name);
      if (!Object.hasOwn(resolutions.get(filename) ?? {}, source)) return null;
      const target = resolutions.get(filename)?.[source];
      if (!target) return null;
      // Delegate source targets back to Vite so aliases, realpaths, queries and
      // other plugins retain their normal resolution semantics.
      return this.resolve(target, importer, { skipSelf: true });
    },

    async load(id, loadOptions) {
      const filename = sourceFile(id);
      if (!filename) return null;
      const target = environment(this, loadOptions?.ssr);
      const { dependencies, resolutions, failed } = stateFor(target.name);
      // Failed first loads have no compiler metadata yet, but their source must
      // remain watched so fixing a diagnostic can recover without a restart.
      this.addWatchFile(filename);
      try {
        const compiled = await compileModule(filename, projectRoot, {
          ...options, root: projectRoot, platform: target.platform,
          environment: options.environments?.[target.name],
        });
        const files = new Set(compiled.dependencies);
        resolutions.set(filename, compiled.resolutions);
        dependencies.set(filename, files);
        // In dev, addWatchFile also creates import-analysis edges. Discovery
        // candidates (e.g. src/tangi.jsonc) may not exist and are not modules.
        if (watcher) watcher.add(compiled.dependencies);
        else for (const dependency of files) this.addWatchFile(dependency);
        failed.delete(filename);
        // Keep compilation and TSX lowering in separate hooks so Vite composes
        // the compiler's Tangi map with the transformer's JavaScript map.
        return { code: compiled.code, map: compiled.map };
      } catch (error) {
        failed.add(filename);
        resolutions.delete(filename);
        this.error({
          id: filename,
          message: `Tangi compilation failed for ${filename}:\n${error instanceof Error ? error.message : String(error)}`,
        });
      }
    },

    async transform(code, id, transformOptions) {
      const filename = sourceFile(id);
      if (!filename) return null;
      const { failed } = stateFor(environment(this, transformOptions?.ssr).name);
      try {
        const result = await transformTsx(code, filename);
        // Vite 8 must not infer the output language from the .tg extension.
        return { code: result.code, map: result.map, moduleType: "js" as const };
      } catch (error) {
        failed.add(filename);
        this.error({
          id: filename,
          message: `Tangi TSX transform failed for ${filename}:\n${error instanceof Error ? error.message : String(error)}`,
        });
      }
    },

    hotUpdate({ file, modules }) {
      invalidateHost();
      const current = (this as unknown as EnvironmentContext).environment!;
      const affected = new Set(modules);
      invalidate(stateFor(current.name), file, current.moduleGraph, affected);
      return [...affected];
    },

    handleHotUpdate({ file, modules, server }) {
      // Vite 6+ invokes hotUpdate separately for each environment. Its legacy
      // hook is client-only and must not invalidate another environment's graph.
      if (Reflect.has(server, "environments")) return;
      invalidateHost();
      const affected = new Set(modules);
      // Vite 5 owns one shared graph for client and SSR.
      for (const state of states.values()) invalidate(state, file, server.moduleGraph, affected);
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
  throw new Error("Tangi requires Vite 5 or later (no TSX transformer found).");
}
