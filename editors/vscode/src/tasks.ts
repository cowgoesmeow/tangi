import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { access } from "node:fs/promises";
import { dirname, join, relative, isAbsolute } from "node:path";

export const run = promisify(execFile);

export async function projectRoot(file: string): Promise<string> {
  let fallback: string | undefined;
  for (let dir = dirname(file); ; dir = dirname(dir)) {
    if (await access(join(dir, "package.json")).then(() => true, () => false)) return dir;
    if (!fallback && await access(join(dir, "tsconfig.json")).then(() => true, () => false)) fallback = dir;
    if (dirname(dir) === dir) break;
  }
  return fallback ?? dirname(file);
}
export function contains(root: string, file: string) {
  const path = relative(root, file);
  return path === "" || (!isAbsolute(path) && path !== ".." && !path.startsWith("../") && !path.startsWith("..\\"));
}

// Tokenize comments and strings as units so braces and test-like text inside
// either cannot select a different test. Offsets are VS Code UTF-16 offsets.
export function nearestTest(source: string, offset: number): string | undefined {
  const pattern = /\/\*|\/\/[^\n]*|"(?:\\[\s\S]|[^"\\])*"|`(?:\\[\s\S]|[^`\\])*`|[A-Za-z_][A-Za-z_0-9]*|[{}]/g;
  const tokens: RegExpExecArray[] = [];
  for (let token; (token = pattern.exec(source));) {
    if (token[0] === "/*") {
      let nesting = 1;
      while (nesting) {
        const open = source.indexOf("/*", pattern.lastIndex);
        const close = source.indexOf("*/", pattern.lastIndex);
        if (close === -1) return;
        if (open !== -1 && open < close) {
          nesting++;
          pattern.lastIndex = open + 2;
        } else {
          nesting--;
          pattern.lastIndex = close + 2;
        }
      }
    } else if (!token[0].startsWith("//")) tokens.push(token);
  }
  let depth = 0;
  let selected: string | undefined;
  const names = new Set<string>();
  for (let index = 0; index < tokens.length; index++) {
    const token = tokens[index];
    if (token[0] === "test" && depth === 0 && tokens[index + 1]?.[0].startsWith('"') && tokens[index + 2]?.[0] === "{") {
      let end = index + 3, nesting = 1;
      for (; end < tokens.length && nesting; end++) {
        if (tokens[end][0] === "{") nesting++;
        if (tokens[end][0] === "}") nesting--;
      }
      if (!nesting) {
        const literal = tokens[index + 1][0].slice(1, -1);
        const name = literal.replace(/\\(u\{[0-9a-fA-F]+\}|u[0-9a-fA-F]{4}|[\s\S])/g, (_, escape: string) => {
          if (escape.startsWith("u")) {
            const code = parseInt(escape.slice(1).replace(/[{}]/g, ""), 16);
            if (code > 0x10ffff || (code >= 0xd800 && code <= 0xdfff)) throw new Error("Invalid test name Unicode escape");
            return String.fromCodePoint(code);
          }
          return ({ n: "\n", t: "\t", r: "\r", "0": "\0", '"': '"', "\\": "\\" } as Record<string, string>)[escape] ?? `\\${escape}`;
        });
        const inside = offset >= token.index! && offset < tokens[end - 1].index! + 1;
        if (inside && name.includes("\0")) throw new Error("Cannot pass a NUL-containing test name to the CLI");
        if ((inside && names.has(name)) || selected === name)
          throw new Error("Duplicate test name. Rename one test before running Test Nearest.");
        if (inside) selected = name;
        names.add(name);
      }
      index = end - 1;
      continue;
    }
    if (token[0] === "{") depth++;
    if (token[0] === "}") depth--;
  }
  return selected;
}

export type TaskDiagnostic = { type: "diagnostic"; file: string; line: number; column: number; severity: string; message: string };
export function diagnostics(stderr: string): TaskDiagnostic[] {
  return stderr.split("\n").flatMap(line => {
    try {
      const value = JSON.parse(line);
      return value.type === "diagnostic" && typeof value.file === "string" && typeof value.message === "string"
        && Number.isInteger(value.line) && value.line > 0 && Number.isInteger(value.column) && value.column > 0 ? [value] : [];
    } catch { return []; }
  });
}
