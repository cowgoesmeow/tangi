import { createModuleHost, findProjectRoot, resolveFloeFile, type FloeOptions } from "@floeorg/core";
import type { BunPlugin } from "bun";
import { dirname, resolve } from "node:path";

export type { FloeOptions };

/** Compile Floe imports in both Bun.plugin() and Bun.build(). */
export default function floe(options: FloeOptions = {}): BunPlugin {
  // Capture an explicit relative root at creation, not after a possible chdir.
  const root = options.root === undefined ? undefined : resolve(options.root);
  if (root !== undefined) options = { ...options, root };
  return {
    name: "floe",
    setup(build) {
      const { loadModule } = createModuleHost();
      const target = build.config?.target;
      const platform = options.platform ?? (target === "browser" ? "client" : target === "node" ? "ssr" : "bun");
      build.onResolve({ filter: /^(?:\.{1,2}[/\\]|\/|[A-Za-z]:[/\\])/ }, (args) => {
        return resolveFloeFile(resolve(args.resolveDir || dirname(args.importer), args.path));
      });
      build.onLoad({ filter: /\.fl$/ }, async (args) => {
        const projectRoot = root ?? findProjectRoot(dirname(args.path));
        // Bun runtime skips onResolve for imports emitted by onLoad. Ask the
        // compiler to rewrite only module-request spans, including aliases.
        const { code } = await loadModule(args.path, projectRoot, { ...options, platform }, true);
        return { contents: code, loader: "tsx" };
      });
    },
  };
}
