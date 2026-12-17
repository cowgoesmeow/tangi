import { createModuleHost, findProjectRoot, type FloeOptions } from "@floeorg/core";
import { existsSync } from "node:fs";
import { dirname, isAbsolute, resolve } from "node:path";
import type { Plugin } from "rolldown";

export type { FloeOptions };

/** Compile Floe imports with Rolldown or tsdown, preserving native TSX lowering. */
export default function floe(options: FloeOptions = {}): Plugin {
  const { loadModule, close } = createModuleHost();
  const roots = new Map<string, string>();
  const resolutions = new Map<string, Record<string, string>>();
  return {
    name: "floe",
    closeBundle: close,
    buildStart() {
      roots.clear();
    },
    async resolveId(source, importer) {
      const imports = importer ? resolutions.get(importer) : undefined;
      if (imports && Object.hasOwn(imports, source)) return imports[source];
      if (!isAbsolute(source) && !/^\.\.?\//.test(source)) return;
      const base = resolve(importer ? dirname(importer) : process.cwd(), source);
      if (base.endsWith(".fl")) return existsSync(base) ? base : undefined;
      if (!existsSync(base + ".fl")) return;
      // Let the bundler resolve conventional modules before trying Floe.
      const conventional = await this.resolve(source, importer, { skipSelf: true });
      if (conventional) return conventional;
      return base + ".fl";
    },
    async load(id) {
      if (!id.endsWith(".fl")) return;
      const directory = dirname(id);
      let root = roots.get(directory);
      if (root === undefined) {
        root = findProjectRoot(directory);
        roots.set(directory, root);
      }
      const result = await loadModule(id, root, options);
      resolutions.set(id, result.resolutions);
      this.addWatchFile(id);
      for (const dependency of result.dependencies) this.addWatchFile(dependency);
      return { code: result.code, moduleType: "tsx" };
    },
  };
}
