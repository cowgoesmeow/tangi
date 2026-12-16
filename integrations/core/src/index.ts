import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { promisify } from "node:util";

const run = promisify(execFile);

export interface FloeOptions {
  /** Override the project-local CLI or the floe executable on PATH. */
  compiler?: string;
  /** Project directory used for tsconfig, imports and output containment. */
  root?: string;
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

/** Compile against current inputs, without reading or mutating the on-disk build mirror. */
export async function compileModule(
  filename: string,
  projectRoot: string,
  options: FloeOptions = {},
): Promise<CompileResult> {
  const cwd = resolve(options.root ?? projectRoot);
  const bin = "node_modules/.bin/floe";
  const local = options.compiler ? undefined : findAncestor(cwd, bin);
  const compiler = options.compiler ?? (local ? join(local, bin) : "floe");
  const { stdout } = await run(compiler, ["build", "--module-json", resolve(cwd, filename)], {
    cwd, encoding: "utf8", timeout: 30_000, maxBuffer: 32 * 1024 * 1024,
  });
  const result = JSON.parse(stdout);
  if (result.version !== 1) throw new Error("Unsupported Floe module protocol: " + result.version);
  const code: string = result.code;
  const inline = /\/\/# sourceMappingURL=data:application\/json[^,]*;base64,([^\s]+)\s*$/.exec(code);
  return {
    code: inline ? code.slice(0, inline.index) : code,
    map: inline ? Buffer.from(inline[1], "base64").toString("utf8") : null,
    dependencies: result.dependencies,
    resolutions: result.resolutions ?? {},
  };
}
