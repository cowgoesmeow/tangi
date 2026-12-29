import { execFile, spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { promisify } from "node:util";
import { createInterface } from "node:readline";

const run = promisify(execFile);

export interface TangiOptions {
  /** Override the project-local CLI or the tangi executable on PATH. */
  compiler?: string;
  /** Project directory used for tsconfig, imports and output containment. */
  root?: string;
  /** Select the configured target matching the bundler's runtime. */
  platform?: "client" | "ssr" | "bun";
  /** Explicit configured Tangi environment, when supplied by the integration. */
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
export function resolveTangiFile(path: string): { path: string } | undefined {
  if (path.endsWith(".tg")) return { path };
  if (!isFile(path + ".tg") || isFile(path)) return;
  for (const extension of NATIVE_EXTENSIONS) {
    if (isFile(path + extension) || isFile(join(path, "index" + extension))) return;
  }
  return { path: path + ".tg" };
}

type ModuleResult = Omit<CompileResult, "map">;
const pending = new Map<string, Promise<ModuleResult>>();

/** A short-lived worker pool owned by one bundler; never caches compiled results.
 * Compiler processes are reused, but each request reloads all filesystem inputs.
 */
export function createModuleHost() {
  const workers = new Map<string, {
    child: ChildProcessWithoutNullStreams;
    request: (filename: string) => Promise<ModuleResult>;
    close: () => void;
  }>();
  const requests = new Map<string, Promise<ModuleResult>>();
  function invalidate() {
    // Work already running may finish for its caller, but new loads must read
    // the new filesystem revision instead of joining that old request.
    requests.clear();
  }
  function close() {
    invalidate();
    for (const worker of workers.values()) worker.close();
    workers.clear();
  }
  async function load(filename: string, projectRoot: string, options: TangiOptions = {}, resolveImports = false): Promise<ModuleResult> {
    const cwd = resolve(options.root ?? projectRoot);
    const bin = "node_modules/.bin/tangi";
    const local = options.compiler ? undefined : findAncestor(cwd, bin);
    const compiler = options.compiler ?? (local ? join(local, bin) : "tangi");
    const args = ["build", "--module-json", "--module-session"];
    if (resolveImports) args.push("--resolve-imports");
    if (options.platform) args.push("--platform", options.platform);
    if (options.environment !== undefined) args.push("--environment", options.environment);
    const key = JSON.stringify([cwd, compiler, args]);
    const path = resolve(cwd, filename);
    const requestKey = JSON.stringify([key, path]);
    const existing = requests.get(requestKey);
    if (existing) return existing;
    let worker = workers.get(key);
    if (!worker) {
      const child = spawn(compiler, args, { cwd, stdio: "pipe" });
      let queue: Promise<unknown> = Promise.resolve();
      let active: { resolve: (value: ModuleResult) => void; reject: (error: Error) => void } | undefined;
      let stderr = "";
      let dead = false;
      let idle: NodeJS.Timeout | undefined;
      const stop = (error = new Error("Tangi module worker closed")) => {
        dead = true;
        clearTimeout(idle);
        if (workers.get(key)?.child === child) workers.delete(key);
        active?.reject(error);
        active = undefined;
        child.kill();
      };
      child.on("error", stop);
      child.on("exit", () => stop(new Error(stderr || "Tangi module worker exited")));
      child.stdin.on("error", stop);
      child.stderr.on("data", (chunk) => { stderr = (stderr + chunk).slice(-32 * 1024 * 1024); });
      createInterface({ input: child.stdout }).on("line", (line) => {
        const current = active;
        active = undefined;
        if (!current) return stop(new Error("Unexpected Tangi module response"));
        try {
          const response = JSON.parse(line);
          if (response.error) current.reject(new Error(response.error));
          else if (response.result?.version !== 1) current.reject(new Error("Unsupported Tangi module protocol"));
          else current.resolve(response.result);
        } catch (error) {
          current.reject(error instanceof Error ? error : new Error(String(error)));
          stop();
        }
        stderr = "";
      });
      worker = {
        child,
        close: stop,
        request(filename) {
          clearTimeout(idle);
          // Use the executor API supported by the project's ES2022 library target.
          const result = queue.then(() => new Promise<ModuleResult>((resolve, reject) => {
            if (dead) {
              reject(new Error("Tangi module worker closed"));
              return;
            }
            const timeout = setTimeout(() => stop(new Error("Tangi module request timed out")), 30_000);
            active = {
              resolve: (value) => { clearTimeout(timeout); resolve(value); },
              reject: (error) => { clearTimeout(timeout); reject(error); },
            };
            child.stdin.write(JSON.stringify(filename) + "\n");
          }));
          queue = result.then(() => {}, () => {});
          void queue.then(() => {
            // Bun runtime has no disposal hook. Idle workers must not keep it alive.
            if (queue === settled) idle = setTimeout(stop, 250);
          });
          const settled = queue;
          return result;
        },
      };
      workers.set(key, worker);
    }
    const result = worker.request(path);
    requests.set(requestKey, result);
    try { return await result; }
    finally { if (requests.get(requestKey) === result) requests.delete(requestKey); }
  }
  return {
    loadModule: load,
    compileModule: async (filename: string, root: string, options: TangiOptions = {}) =>
      separateMap(await load(filename, root, options)),
    close,
    invalidate,
  };
}
/** Compile against current inputs, without reading or mutating the on-disk build mirror. */
export async function loadModule(
  filename: string,
  projectRoot: string,
  options: TangiOptions = {},
  resolveImports = false,
): Promise<Omit<CompileResult, "map">> {
  const cwd = resolve(options.root ?? projectRoot);
  const bin = "node_modules/.bin/tangi";
  const local = options.compiler ? undefined : findAncestor(cwd, bin);
  const compiler = options.compiler ?? (local ? join(local, bin) : "tangi");
  const args = ["build", "--module-json"];
  if (resolveImports) args.push("--resolve-imports");
  if (options.platform) args.push("--platform", options.platform);
  if (options.environment !== undefined) args.push("--environment", options.environment);
  args.push(resolve(cwd, filename));
  const key = JSON.stringify([cwd, compiler, args]);
  let request = pending.get(key);
  if (!request) {
    request = run(compiler, args, {
      cwd, encoding: "utf8", timeout: 30_000, maxBuffer: 32 * 1024 * 1024,
    }).then(({ stdout }) => {
      const result = JSON.parse(stdout);
      if (result.version !== 1) throw new Error("Unsupported Tangi module protocol: " + result.version);
      return { code: result.code, dependencies: result.dependencies, resolutions: result.resolutions ?? {} };
    });
    pending.set(key, request);
  }
  try { return await request; }
  finally { if (pending.get(key) === request) pending.delete(key); }
}

/** Separate the input map for plugin APIs like Vite that compose it explicitly. */
export async function compileModule(
  filename: string,
  projectRoot: string,
  options: TangiOptions = {},
): Promise<CompileResult> {
  return separateMap(await loadModule(filename, projectRoot, options));
}

function separateMap({ code, dependencies, resolutions }: ModuleResult): CompileResult {
  const inline = /\/\/# sourceMappingURL=data:application\/json[^,]*;base64,([^\s]+)\s*$/.exec(code);
  return {
    code: inline ? code.slice(0, inline.index) : code,
    map: inline ? Buffer.from(inline[1], "base64").toString("utf8") : null,
    dependencies, resolutions,
  };
}
