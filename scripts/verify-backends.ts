#!/usr/bin/env bun
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { basename, join, relative, resolve } from "node:path";
import { strictOutput } from "./strict-output";

const root = resolve(import.meta.dir, "..");
const compiler = resolve(process.env.TANGI ?? join(process.env.CARGO_TARGET_DIR ?? "target", "x86_64-unknown-linux-gnu/release/tangi"));
const tsc = join(root, "node_modules/typescript/bin/tsc");
let failures = 0;

function run(command: string, args: string[], cwd: string) {
  const result = spawnSync(command, args, { cwd, encoding: "utf8", timeout: 30_000 });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} ${args.join(" ")}\n${result.stdout}${result.stderr}`);
}

function files(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    return entry.isDirectory() ? files(path) : [path];
  }).sort();
}

for (const app of ["hono-api", "stream-chat", "todo-app", "store"]) {
  const cwd = join(root, "examples", app);
  mkdirSync(join(cwd, ".tangi"), { recursive: true });
  const out = mkdtempSync(join(cwd, ".tangi/parity."));
  try {
    // These apps consume external packages and handwritten TS/TSX. Check the
    // actual TS target independently rather than require TSRS JS dependency emit.
    const outputs = ["default", "explicit"].map((mode) => {
      const target = join(out, mode);
      run(compiler, ["build", "src", "--emit", "ts", "--out-dir", target,
        ...(mode === "explicit" ? ["--backend", "oxc"] : [])], cwd);
      const sources = files(join(cwd, "src")).filter((path) => path.endsWith(".tg"));
      if (!sources.length) throw new Error(`No Tangi inputs in ${app}`);
      for (const source of sources) {
        const stem = join(target, relative(cwd, source)).slice(0, -3);
        if (basename(source).includes(".test.")) {
          if ([".ts", ".tsx", ".d.tg.ts"].some(ext => existsSync(stem + ext))) {
            throw new Error("Test module shipped: " + source);
          }
          continue;
        }
        const body = existsSync(`${stem}.tsx`) ? `${stem}.tsx` : `${stem}.ts`;
        const code = readFileSync(body, "utf8");
        const suppression = code.match(/^\s*\/\/+\s*@ts-(?:nocheck|ignore|expect-error)/im);
        if (!code.trim() || suppression) {
          throw new Error(`Invalid body: ${body} (${suppression?.[0] ?? "empty"})`);
        }
        const encoded = code.match(/sourceMappingURL=data:application\/json;[^,]*base64,([^\s]+)/)?.[1];
        if (!encoded) throw new Error(`Missing source map: ${body}`);
        const map = JSON.parse(Buffer.from(encoded, "base64").toString("utf8"));
        if (map.version !== 3 || !map.mappings || !map.sources?.length || !map.sourcesContent?.length) {
          throw new Error(`Incomplete source map: ${body}`);
        }
        if (!readFileSync(`${stem}.d.tg.ts`, "utf8").trim()) {
          throw new Error(`Missing declarations: ${stem}`);
        }
      }
      run("bun", [tsc, "--pretty", "false", "-p", strictOutput(cwd, target)], cwd);
      return new Map(files(target).filter((path) => /\.(?:ts|tsx|map)$/.test(path)).map((path) => [
        relative(target, path), readFileSync(path, "utf8").replaceAll(target, "<output>"),
      ]));
    });
    const [implicit, explicit] = outputs;
    if (!implicit || !explicit || implicit.size !== explicit.size ||
        [...implicit].some(([path, content]) => explicit.get(path) !== content)) {
      throw new Error("Default and explicit Oxc artifacts differ");
    }
    console.log(app, "default/explicit TS + declarations + maps + strict tsc PASS");
  } catch (error) {
    failures++;
    console.error(app, error instanceof Error ? error.message : error);
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
}
if (failures) process.exitCode = 1;
