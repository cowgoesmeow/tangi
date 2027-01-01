import { createModuleHost, findProjectRoot, resolveTangiFile, type TangiOptions } from "@tangilang/core";
import type { BunPlugin } from "bun";
import { dirname, resolve } from "node:path";

export type { TangiOptions };

/** Compile Tangi imports in both Bun.plugin() and Bun.build(). */
export default function tangi(options: TangiOptions = {}): BunPlugin {
  // Capture an explicit relative root at creation, not after a possible chdir.
  const root = options.root === undefined ? undefined : resolve(options.root);
  if (root !== undefined) options = { ...options, root };
  return {
    name: "tangi",
    setup(build) {
      const { loadModule } = createModuleHost();
      const target = build.config?.target;
      const platform = options.platform ?? (target === "browser" ? "client" : target === "node" ? "ssr" : "bun");
      build.onResolve({ filter: /^(?:\.{1,2}[/\\]|\/|[A-Za-z]:[/\\])/ }, (args) => {
        return resolveTangiFile(resolve(args.resolveDir || dirname(args.importer), args.path));
      });
      build.onLoad({ filter: /\.tg$/ }, async (args) => {
        const projectRoot = root ?? findProjectRoot(dirname(args.path));
        // Bun runtime skips onResolve for imports emitted by onLoad. Ask the
        // compiler to rewrite only module-request spans, including aliases.
        const { code } = await loadModule(args.path, projectRoot, { ...options, platform }, true);
        // Host imports must resolve beside the original .tg module, never the
        // project root or a generated-output directory.
        return { contents: code, loader: "tsx", resolveDir: dirname(args.path) };
      });
    },
  };
}
