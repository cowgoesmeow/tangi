import { existsSync, readFileSync, readdirSync, realpathSync, lstatSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

export function ownerRoot(file: string): string {
  let fallback: string | undefined;
  for (let dir = dirname(file); ; dir = dirname(dir)) {
    if (existsSync(join(dir, "package.json"))) return dir;
    if (!fallback && existsSync(join(dir, "tsconfig.json"))) fallback = dir;
    if (dirname(dir) === dir) return fallback ?? dirname(file);
  }
}

// Snapshot the task's source set and its relative import closure, not every
// sibling project. Reading bytes also catches atomic replacements and edits
// whose size and timestamps happen to agree.
export function inputSnapshot(root: string): Map<string, string> {
  const files = new Map<string, string>();
  const visited = new Set<string>();
  const directories = new Set<string>();
  function visit(path: string) {
    if (visited.has(path)) return;
    visited.add(path);
    let source: string;
    try { source = readFileSync(path, "utf8"); } catch { files.set(path, "\0missing"); return; }
    files.set(path, source);
    const canonical = realpathSync(path);
    if (canonical !== path) files.set(canonical, source);
    for (const match of source.matchAll(/\b(?:from\s*|import\s*\(?|require\s*\()\s*["']([^"']+)["']/g)) {
      if (!match[1].startsWith(".")) {
        const name = match[1].split("/").slice(0, match[1].startsWith("@") ? 2 : 1).join("/");
        for (let dir = dirname(path); ; dir = dirname(dir)) {
          const link = join(dir, "node_modules", name);
          if (existsSync(link)) {
            if (lstatSync(link).isSymbolicLink()) walk(realpathSync(link));
            break;
          }
          if (dirname(dir) === dir) break;
        }
        continue;
      }
      const base = resolve(dirname(path), match[1]);
      const candidates = [base, ...[".fl", ".ts", ".tsx", ".js", ".json", "/index.fl", "/index.ts"].map(suffix => base + suffix)];
      if (base.endsWith(".js")) candidates.unshift(...[".fl", ".ts", ".tsx"].map(suffix => base.slice(0, -3) + suffix));
      const dependency = candidates.find(candidate => { try { return statSync(candidate).isFile(); } catch { return false; } });
      if (dependency) visit(dependency);
      else files.set(base, "\0missing");
    }
  }
  function walk(dir: string) {
    const canonical = realpathSync(dir);
    if (directories.has(canonical)) return;
    directories.add(canonical);
    let output = join(dir, ".floe");
    try {
      const settings = JSON.parse(readFileSync(join(dir, "package.json"), "utf8")).floe;
      if (typeof settings?.outDir === "string") output = resolve(dir, settings.outDir);
    } catch { /* Missing or invalid manifests are diagnosed by the task. */ }
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (["node_modules", ".git", ".jj", ".floe", "target", "dist"].includes(entry.name)) continue;
      const path = join(dir, entry.name);
      if (path === output) continue;
      if (entry.isDirectory()) walk(path);
      else if (/\.(fl|tsx?|jsx?|json)$/.test(entry.name) || /^(mise\.toml|\.mise\.toml|\.tool-versions)$/.test(entry.name)) visit(path);
    }
  }
  walk(root);
  return files;
}
export function sameInputs(before: Map<string, string>, after: Map<string, string>): boolean {
  return before.size === after.size && [...before].every(([path, source]) => after.get(path) === source);
}
