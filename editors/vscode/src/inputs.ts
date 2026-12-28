import { existsSync, type Dirent } from "node:fs";
import { readFile, readdir, realpath, lstat, stat } from "node:fs/promises";
import { dirname, join, relative, resolve, extname, isAbsolute } from "node:path";

export function ownerRoot(file: string): string {
  let fallback: string | undefined;
  for (let dir = dirname(file); ; dir = dirname(dir)) {
    if (existsSync(join(dir, "package.json"))) return dir;
    if (!fallback && existsSync(join(dir, "tsconfig.json"))) fallback = dir;
    if (dirname(dir) === dir) return fallback ?? dirname(file);
  }
}
const ignored: Record<string, true> = { node_modules: true, ".git": true, ".jj": true, ".floe": true, target: true, dist: true };
const sourceFile = (file: string) => /\.(fl|tsx?|jsx?|json)$/.test(file) || /^(mise\.toml|\.mise\.toml|\.tool-versions)$/.test(file.split(/[\\/]/).pop()!);
function within(root: string, file: string) {
  const path = relative(root, file);
  return path === "" || (!isAbsolute(path) && path !== ".." && !path.startsWith(`..${process.platform === "win32" ? "\\" : "/"}`));
}
async function signature(path: string): Promise<string | undefined> {
  try {
    const value = await stat(path, { bigint: true });
    return `${value.dev}:${value.ino}:${value.mode}:${value.size}:${value.mtimeNs}:${value.ctimeNs}`;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT" || (error as NodeJS.ErrnoException).code === "ENOTDIR") return;
    throw error;
  }
}
function candidates(base: string) {
  const extension = extname(base);
  const stem = [".js", ".jsx", ".ts", ".tsx"].includes(extension) ? base.slice(0, -extension.length) : base;
  return [...new Set([
    ...(extension === ".fl" ? [base] : [base + ".fl", join(base, "index.fl")]),
    ...([".ts", ".tsx"].includes(extension) ? [base] : []),
    ...[".ts", ".tsx", ".d.ts"].map(suffix => stem + suffix),
    ...["index.ts", "index.tsx", "index.d.ts"].map(name => join(base, name)),
    base, base + ".js", base + ".json",
  ])];
}

// Discover source text once using asynchronous filesystem operations. Publication
// checks reuse file metadata and directory inventories; they never reread source.
export async function collectInputs(root: string) {
  const files = new Map<string, string | undefined>();
  const directories = new Map<string, string>();
  const outputs = new Set<string>();
  const outputCache = new Map<string, Promise<string | undefined>>();
  const visited = new Set<string>();
  async function outputFor(dir: string): Promise<string | undefined> {
    let pending = outputCache.get(dir);
    if (!pending) {
      pending = (async () => {
        let source: string;
        try { source = await readFile(join(dir, "package.json"), "utf8"); }
        catch (error) {
          if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
          return dirname(dir) === dir ? undefined : outputFor(dirname(dir));
        }
        let output = join(dir, ".floe");
        try {
          const settings = JSON.parse(source).floe;
          if (typeof settings?.outDir === "string") output = resolve(dir, settings.outDir);
        } catch { /* Invalid manifests are diagnosed by the compiler. */ }
        outputs.add(output);
        return output;
      })();
      outputCache.set(dir, pending);
    }
    return pending;
  }
  async function excluded(path: string) {
    if (path.split(/[\\/]/).some(part => ignored[part] === true)) return true;
    const output = await outputFor(dirname(path));
    return output !== undefined && within(output, path);
  }
  async function inventory(dir: string) {
    const entries = [];
    for (const entry of await readdir(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if ((entry.isDirectory() || sourceFile(path)) && !await excluded(path)) entries.push(entry);
    }
    entries.sort((a, b) => a.name.localeCompare(b.name));
    return entries;
  }
  const describe = (entries: Dirent[]) => entries.map(entry => `${entry.isDirectory() ? "d" : "f"}:${entry.name}`).join("\n");
  async function visit(path: string) {
    if (visited.has(path) || await excluded(path)) return;
    visited.add(path);
    files.set(path, await signature(path));
    const canonical = await realpath(path);
    if (canonical !== path) files.set(canonical, await signature(canonical));
    if (!/\.(fl|tsx?|jsx?)$/.test(path)) return;
    const source = await readFile(path, "utf8");
    for (const match of source.matchAll(/\b(?:from\s*|import\s*\(?|require\s*\()\s*["']([^"']+)["']/g)) {
      if (!match[1].startsWith(".")) {
        const name = match[1].split("/").slice(0, match[1].startsWith("@") ? 2 : 1).join("/");
        for (let dir = dirname(path); ; dir = dirname(dir)) {
          const link = join(dir, "node_modules", name);
          const entry = await lstat(link).catch((error: NodeJS.ErrnoException) => {
            if (error.code !== "ENOENT" && error.code !== "ENOTDIR") throw error;
          });
          if (entry) {
            if (entry.isSymbolicLink()) await walk(await realpath(link));
            break;
          }
          if (dirname(dir) === dir) break;
        }
      } else {
        for (const candidate of candidates(resolve(dirname(path), match[1]))) {
          if (await excluded(candidate)) continue;
          const value = await signature(candidate);
          if (!value) files.set(candidate, undefined);
          else if ((await stat(candidate)).isFile()) { await visit(candidate); break; }
        }
      }
    }
  }
  async function walk(dir: string) {
    const canonical = await realpath(dir);
    if (directories.has(canonical)) return;
    const entries = await inventory(canonical);
    directories.set(canonical, describe(entries));
    for (const entry of entries) {
      const path = join(canonical, entry.name);
      if (entry.isDirectory()) await walk(path);
      else await visit(path);
    }
  }
  await walk(root);
  return {
    has: (path: string) => files.has(path),
    affects: (path: string) => files.has(path) || (within(root, path) && sourceFile(path) && !path.split(/[\\/]/).some(part => ignored[part] === true) && ![...outputs].some(output => within(output, path))),
    async current() {
      for (const [path, before] of files) if (await signature(path) !== before) return false;
      for (const [dir, before] of directories) {
        try { if (describe(await inventory(dir)) !== before) return false; }
        catch (error) {
          if ((error as NodeJS.ErrnoException).code === "ENOENT") return false;
          throw error;
        }
      }
      return true;
    },
  };
}
