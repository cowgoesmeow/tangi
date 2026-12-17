import { execFile } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { promisify } from "node:util";

const run = promisify(execFile);

export interface FloeOptions {
  /** Override the project-local CLI or the floe executable on PATH. */
  compiler?: string;
  /** Project directory used for tsconfig, imports and output containment. */
  root?: string;
  /** Select the configured target matching the bundler's runtime. */
  platform?: "client" | "ssr" | "bun";
  /** Explicit configured Floe environment, when supplied by the integration. */
  environment?: string;
}


export interface CompileResult {
  code: string;
  map: string | null;
  dependencies: string[];
  /** Source import targets supplied by the compiler, keyed by emitted specifier. */
  resolutions: Record<string, string>;
}

function findAncestor(start: string, marker: string): string | undefined {
  for (let dir = resolve(start); ; dir = dirname(dir)) {
    if (existsSync(join(dir, marker))) return dir;
    if (dirname(dir) === dir) return;
  }
}

export function findProjectRoot(start: string): string {
  return findAncestor(start, "package.json") ?? findAncestor(start, "node_modules") ?? resolve(start);
}

const NATIVE_EXTENSIONS = [".tsx", ".ts", ".jsx", ".js", ".mjs", ".cjs", ".mts", ".cts", ".json", ".node"];
const isFile = (path: string) => statSync(path, { throwIfNoEntry: false })?.isFile() === true;

/** Bun and esbuild should only claim an extensionless request if no native file wins. */
export function resolveFloeFile(path: string): { path: string } | undefined {
  if (path.endsWith(".fl")) return { path };
  if (!isFile(path + ".fl") || isFile(path)) return;
  for (const extension of NATIVE_EXTENSIONS) {
    if (isFile(path + extension) || isFile(join(path, "index" + extension))) return;
  }
  return { path: path + ".fl" };
}

/** Compile against current inputs, without reading or mutating the on-disk build mirror. */
export async function loadModule(
  filename: string,
  projectRoot: string,
  options: FloeOptions = {},
  resolveImports = false,
): Promise<Omit<CompileResult, "map">> {
  const cwd = resolve(options.root ?? projectRoot);
  const bin = "node_modules/.bin/floe";
  const local = options.compiler ? undefined : findAncestor(cwd, bin);
  const compiler = options.compiler ?? (local ? join(local, bin) : "floe");
  const args = ["build", "--module-json"];
  if (resolveImports) args.push("--resolve-imports");
  if (options.platform) args.push("--platform", options.platform);
  if (options.environment !== undefined) args.push("--environment", options.environment);
  args.push(resolve(cwd, filename));
  const { stdout } = await run(compiler, args, {
    cwd, encoding: "utf8", timeout: 30_000, maxBuffer: 32 * 1024 * 1024,
  });
  const result = JSON.parse(stdout);
  if (result.version !== 1) throw new Error("Unsupported Floe module protocol: " + result.version);
  return { code: result.code, dependencies: result.dependencies, resolutions: result.resolutions ?? {} };
}

/** Separate the input map for plugin APIs like Vite that compose it explicitly. */
export async function compileModule(
  filename: string,
  projectRoot: string,
  options: FloeOptions = {},
): Promise<CompileResult> {
  const { code, dependencies, resolutions } = await loadModule(filename, projectRoot, options);
  const inline = /\/\/# sourceMappingURL=data:application\/json[^,]*;base64,([^\s]+)\s*$/.exec(code);
  return {
    code: inline ? code.slice(0, inline.index) : code,
    map: inline ? Buffer.from(inline[1], "base64").toString("utf8") : null,
    dependencies, resolutions,
  };
}
