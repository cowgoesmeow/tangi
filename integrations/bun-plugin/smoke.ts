import assert from "node:assert/strict";
import { mkdtemp, mkdir, writeFile, rm, symlink } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import tangi from "./dist/index.js";

const bun = process.execPath;
assert.equal(Bun.version, "1.4.5", "Run this integration smoke with Bun 1.4.5");
const temporary = await mkdtemp(join(tmpdir(), "tangi-bun-"));
const root = join(temporary, "project");
const src = join(root, "src");
const pluginURL = new URL("./dist/index.js", import.meta.url).href;
try {
  await mkdir(src, { recursive: true });
  await writeFile(join(root, "package.json"), '{"type":"module"}');
  const dependency = join(src, "dependency.tg");
  const module = join(src, "answer.tg");
  const library = join(root, "library");
  await mkdir(library, { recursive: true });
  await mkdir(join(root, "node_modules", "@fixture"), { recursive: true });
  await symlink(library, join(root, "node_modules", "@fixture", "library"), "dir");
  await writeFile(join(library, "package.json"), JSON.stringify({
    name: "@fixture/library", type: "module",
    exports: { ".": { tangi: "./index.tg", import: "./index.js" } },
  }));
  await writeFile(join(library, "index.tg"), "export fn offset(): number { 0 }\n");
  await writeFile(join(library, "index.js"), "export const offset = () => 999;\n");
  await writeFile(dependency, "export fn value(): number { 42 }\n");
  await writeFile(module, 'import { value } from "./dependency"\nimport { offset } from "@fixture/library"\nexport fn answer(): number { value() + offset() }\n');
  await writeFile(join(src, "native.tg"), "export fn native(): number { 999 }\n");
  await writeFile(join(src, "native.ts"), "export const native = () => 7;\n");
  await writeFile(join(src, "javascript.tg"), "export fn javascript(): number { 999 }\n");
  await writeFile(join(src, "javascript.js"), "export const javascript = () => 8;\n");
  await writeFile(join(src, "edge.ts"), `export class DomainError extends Error {}
let calls = 0;
export function failure(): Error { return new DomainError("mixed"); }
export function tick(): number { return ++calls; }
`);
  await writeFile(join(src, "identity.tg"), 'import { failure, tick } from "./edge"\nexport fn failureFromTangi(): Error { failure() }\nexport fn tickFromTangi(): number { tick() }\n');
  const identity = `import { DomainError, tick } from "./edge.ts";
import { failureFromTangi, tickFromTangi } from "./identity.tg";
if (!(failureFromTangi() instanceof DomainError)) throw new Error("split host class identity");
if (tickFromTangi() !== 1 || tick() !== 2) throw new Error("split host singleton identity");
`;
  const entry = join(src, "entry.ts");
  await writeFile(entry, `${identity}import { answer } from "./answer.tg";
import { answer as extensionless } from "./answer";
import { native } from "./native";
import { javascript } from "./javascript";
console.log(JSON.stringify([answer(), extensionless(), native(), javascript()]));
`);
  const runtimeEntry = join(src, "runtime-entry.ts");
  await writeFile(runtimeEntry, `${identity}import { answer } from "./answer.tg";
import { native } from "./native";
import { javascript } from "./javascript";
console.log(JSON.stringify([answer(), native(), javascript()]));`);
  const runner = join(temporary, "runtime.ts");
  await writeFile(runner, `import { plugin } from "bun";
import tangi from ${JSON.stringify(pluginURL)};
plugin(tangi());
await import(${JSON.stringify(pathToFileURL(runtimeEntry).href)});
`);
  // Dynamic import intentionally exercises the registration-before-load boundary.
  async function runtime(expected: number[]) {
    const process = Bun.spawn([bun, runner], { cwd: temporary, stdout: "pipe", stderr: "pipe" });
    const [stdout, stderr, status] = await Promise.all([
      new Response(process.stdout).text(), new Response(process.stderr).text(), process.exited,
    ]);
    assert.equal(status, 0, stderr);
    assert.deepEqual(JSON.parse(stdout.trim()), expected);
  }
  const plugin = tangi();
  async function bundle(expected: number[]) {
    const loads = new Map<string, number>();
    const result = await Bun.build({ entrypoints: [entry], target: "bun", plugins: [{
      name: "count-tangi-loads",
      setup(build) {
        build.onLoad({ filter: /\.tg$/ }, args => {
          loads.set(args.path, (loads.get(args.path) ?? 0) + 1);
        });
      },
    }, plugin], sourcemap: "external" });
    assert.equal(result.success, true, result.logs.map(String).join("\n"));
    assert.ok(loads.has(module), "The observer must see the Tangi entry");
    assert.ok([...loads.values()].every(count => count === 1), "Each canonical module must compile only once per build");
    const sourceMap = JSON.parse(await result.outputs.find(output => output.path.endsWith(".map"))!.text());
    assert.ok(sourceMap.sources.some((source: string) => source.endsWith("answer.tg")), "Build maps must retain Tangi sources");
    const output = join(temporary, "bundle.mjs");
    await writeFile(output, await result.outputs.find(output => !output.path.endsWith(".map"))!.text());
    const process = Bun.spawn([bun, output], { cwd: temporary, stdout: "pipe", stderr: "pipe" });
    const [stdout, stderr, status] = await Promise.all([
      new Response(process.stdout).text(), new Response(process.stderr).text(), process.exited,
    ]);
    assert.equal(status, 0, stderr);
    assert.deepEqual(JSON.parse(stdout.trim()), expected);
  }
  await runtime([42, 7, 8]);
  await bundle([42, 42, 7, 8]);
  // Reuse exactly the same plugin after a dependency-only edit.
  await writeFile(dependency, "export fn value(): number { 43 }\n");
  await bundle([43, 43, 7, 8]);
  await runtime([43, 7, 8]);
  await writeFile(module, "export fn answer(): number { 44 }\n");
  await bundle([44, 44, 7, 8]);
  await runtime([44, 7, 8]);
  await writeFile(module, "export fn answer( -> = {\n");
  let diagnostics = "";
  try {
    const result = await Bun.build({ entrypoints: [entry], target: "bun", plugins: [plugin], throw: false });
    assert.equal(result.success, false, "Invalid Tangi must fail the bundle");
    diagnostics = result.logs.map(String).join("\n");
  } catch (error) {
    diagnostics = String(error);
  }
  assert.match(diagnostics, /answer\.tg/, "Bundle errors must retain compiler diagnostics and source filename");
  const failed = Bun.spawn([bun, runner], { cwd: temporary, stdout: "pipe", stderr: "pipe" });
  const [stderr, status] = await Promise.all([new Response(failed.stderr).text(), failed.exited]);
  assert.notEqual(status, 0, "Invalid Tangi must fail runtime import");
  assert.match(stderr, /answer\.tg/);
  // A failure must not poison subsequent builds.
  await writeFile(module, "export fn answer(): number { 45 }\n");
  await bundle([45, 45, 7, 8]);
  console.log("Bun runtime, builds, precedence, root discovery, rebuilds and diagnostics passed");
} finally {
  await rm(temporary, { recursive: true, force: true });
}
