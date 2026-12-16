import { compileModule, findProjectRoot, type FloeOptions } from "@floeorg/core";
import type { BunPlugin } from "bun";
import { statSync } from "node:fs";
import { dirname, extname, isAbsolute, join, resolve } from "node:path";

export type { FloeOptions };

const NATIVE_EXTENSIONS = [".tsx", ".ts", ".jsx", ".js", ".mjs", ".cjs", ".mts", ".cts", ".json", ".node"];
const isFile = (path: string): boolean => statSync(path, { throwIfNoEntry: false })?.isFile() === true;

/** Compile Floe imports in both Bun.plugin() and Bun.build(). */
export default function floe(options: FloeOptions = {}): BunPlugin {
  // Capture an explicit relative root at creation, not after a possible chdir.
  const root = options.root === undefined ? undefined : resolve(options.root);
  return {
    name: "floe",
    setup(build) {
      build.onResolve({ filter: /^(?:\.{1,2}[/\\]|\/|[A-Za-z]:[/\\])/ }, (args) => {
        const path = isAbsolute(args.path)
          ? args.path
          : resolve(args.resolveDir || dirname(args.importer), args.path);
        if (path.endsWith(".fl")) return { path };
        if (extname(path) !== "") return;
        // Leave native files and directory indexes to Bun, including mixed projects.
        if (isFile(path)) return;
        for (const extension of NATIVE_EXTENSIONS) {
          if (isFile(path + extension) || isFile(join(path, "index" + extension))) return;
        }
        if (isFile(path + ".fl")) return { path: path + ".fl" };
      });
      build.onLoad({ filter: /\.fl$/ }, async (args) => {
        const projectRoot = root ?? findProjectRoot(dirname(args.path));
        // Never retain generated code across loads: both direct edits and dependency
        // edits must be visible when a build is repeated with this plugin instance.
        // Compiler diagnostics propagate through Bun's native error reporting.
        const { code } = await compileModule(args.path, projectRoot, options);
        return { contents: code, loader: "tsx" };
      });
    },
  };
}
