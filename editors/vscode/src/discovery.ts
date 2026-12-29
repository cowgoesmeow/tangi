import { execFile } from "node:child_process";
import { constants } from "node:fs";
import { access, readFile } from "node:fs/promises";
import { delimiter, isAbsolute, join, resolve } from "node:path";
import { promisify } from "node:util";

export type Compiler = {
  path: string;
  version: string;
  source: "Configured" | "mise" | "PATH" | "Managed";
};
type Options = {
  serverPath: string;
  useMise: boolean;
  cwd?: string;
  version: string;
  exact: boolean;
  cached: () => Promise<string | undefined>;
};
const execute = promisify(execFile);

async function run(path: string, args: string[], cwd?: string): Promise<string> {
  const result = await execute(path, args, {
    cwd,
    timeout: 5000,
    maxBuffer: 1024 * 1024,
    windowsHide: true,
    env: { ...process.env, MISE_AUTO_INSTALL: "0" },
  });
  return result.stdout.trim();
}

async function executable(path: string): Promise<string | undefined> {
  try {
    await access(path, process.platform === "win32" ? constants.F_OK : constants.X_OK);
    // Preserve argv[0]-sensitive symlinks such as mise shims.
    return resolve(path);
  } catch {
    return undefined;
  }
}

async function onPath(name: string): Promise<string[]> {
  const found: string[] = [];
  // Never let an empty or relative PATH component search the workspace.
  for (const dir of (process.env.PATH ?? "").split(delimiter)) {
    if (!isAbsolute(dir)) continue;
    const names =
      process.platform === "win32" && !name.toLowerCase().endsWith(".exe")
        ? [name + ".exe", name]
        : [name];
    for (const candidate of names) {
      const path = await executable(join(dir, candidate));
      if (path && !found.includes(path)) found.push(path);
    }
  }
  return found;
}

async function inspect(
  path: string,
  source: Compiler["source"],
  options: Options,
): Promise<Compiler> {
  const output = await run(path, ["--version"], options.cwd);
  const version = /^tangi\s+((?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))\s*$/.exec(output)?.[1];
  if (!version) throw new Error(`Not a tangi compiler: ${path} (${output}).`);
  if (options.exact && version !== options.version) {
    throw new Error(
      `Compiler ${path} is ${version}, but compiler.version requires ${options.version}. Update the compiler selection or compiler.version.`,
    );
  }
  return { path, version, source };
}

export async function discover(options: Options): Promise<Compiler | undefined> {
  const configured = options.serverPath.trim();
  if (configured) {
    const path =
      configured.includes("/") || configured.includes("\\") || isAbsolute(configured)
        ? await executable(resolve(options.cwd ?? process.cwd(), configured))
        : (await onPath(configured))[0];
    if (!path)
      throw new Error(
        `Configured compiler not found: ${configured}. Set serverPath to an executable absolute path, or clear it for automatic discovery.`,
      );
    return inspect(path, "Configured", options);
  }
  if (options.useMise && options.cwd) {
    const mise = (await onPath("mise"))[0];
    if (!mise) {
      for (const file of [
        "mise.toml",
        ".mise.toml",
        "mise.local.toml",
        ".mise.local.toml",
        ".tool-versions",
      ]) {
        const text = await readFile(join(options.cwd, file), "utf8").catch((error) => {
          if (error.code !== "ENOENT") throw error;
          return "";
        });
        if (/^\s*['"]?(?:github:cowgoesmeow\/tangi-releases|tangi)['"]?\s*(?:=|\s+\d)/m.test(text)) {
          throw new Error(
            `This project pins Tangi in ${file}. Install mise or explicitly select its compiler.`,
          );
        }
      }
    }
    if (mise) {
      let records: Record<string, { installed: boolean; version: string }[]>;
      try {
        records = JSON.parse(
          await run(mise, ["ls", "--current", "--no-global", "--json"], options.cwd),
        );
      } catch (error) {
        throw new Error(
          `Cannot read project mise pins. Run mise trust and mise ls --current --no-global in ${options.cwd}, then retry. ${String(error)}`,
        );
      }
      const pins = Object.entries(records).filter(([tool]) =>
        /(^|[:/])tangi(?:-releases)?$/.test(tool),
      );
      if (pins.length) {
        const [tool, versions] = pins[0]!;
        const pin = versions[0];
        if (!pin?.installed)
          throw new Error(
            `Project mise pin ${tool}@${pin?.version ?? "unknown"} is not installed. Run mise trust, then mise install in ${options.cwd}, and retry. Automatic installation is disabled.`,
          );
        try {
          const selected = await run(
            mise,
            ["which", "tangi", "--tool", `${tool}@${pin.version}`],
            options.cwd,
          );
          const path = isAbsolute(selected) ? await executable(selected) : undefined;
          if (!path) throw new Error("mise did not return an absolute executable");
          return await inspect(path, "mise", options);
        } catch (error) {
          throw new Error(
            `Cannot use project mise compiler. Run mise trust and mise install in ${options.cwd}, or update its pin. ${String(error)}`,
          );
        }
      }
    }
  }
  for (const path of await onPath("tangi")) {
    try {
      const compiler = await inspect(path, "PATH", options);
      if (
        options.exact ||
        compiler.version.split(".").slice(0, 2).join(".") ===
          options.version.split(".").slice(0, 2).join(".")
      )
        return compiler;
    } catch {
      /* An unrelated or incompatible PATH compiler does not override managed discovery. */
    }
  }
  const cached = await options.cached();
  if (!cached) return undefined;
  const path = isAbsolute(cached) ? await executable(cached) : undefined;
  if (!path) throw new Error(`Managed compiler is not an absolute executable: ${cached}.`);
  return inspect(path, "Managed", options);
}
