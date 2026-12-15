import assert from "node:assert/strict";
import { mkdtemp, mkdir, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import floe from "./dist/index.js";

const bun = process.execPath;
assert.equal(Bun.version, "1.4.5", "Run this integration smoke with Bun 1.4.5");
const temporary = await mkdtemp(join(tmpdir(), "floe-bun-"));
const root = join(temporary, "project");
const src = join(root, "src");
const pluginURL = new URL("./dist/index.js", import.meta.url).href;
try {
  await mkdir(src, { recursive: true });
  await writeFile(join(root, "package.json"), '{"type":"module"}');
  const dependency = join(src, "dependency.fl");
  const module = join(src, "answer.fl");
  await writeFile(dependency, "export let value() -> number = { 42 }\n");
  await writeFile(module, 'import { value } from "./dependency"\nexport let answer() -> number = { value() }\n');
  await writeFile(join(src, "native.fl"), "export let native() -> number = { 999 }\n");
  await writeFile(join(src, "native.ts"), "export const native = () => 7;\n");
  await writeFile(join(src, "javascript.fl"), "export let javascript() -> number = { 999 }\n");
  await writeFile(join(src, "javascript.js"), "export const javascript = () => 8;\n");
  const entry = join(src, "entry.ts");
  await writeFile(entry, `import { answer } from "./answer.fl";
import { answer as extensionless } from "./answer";
import { native } from "./native";
import { javascript } from "./javascript";
console.log(JSON.stringify([answer(), extensionless(), native(), javascript()]));
`);
  const runtimeEntry = join(src, "runtime-entry.ts");
  await writeFile(runtimeEntry, `import { answer } from "./answer.fl";
import { native } from "./native";
import { javascript } from "./javascript";
console.log(JSON.stringify([answer(), native(), javascript()]));`);
  const runner = join(temporary, "runtime.ts");
  await writeFile(runner, `import { plugin } from "bun";
import floe from ${JSON.stringify(pluginURL)};
plugin(floe());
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
  const plugin = floe();
  async function bundle(expected: number[]) {
    const result = await Bun.build({ entrypoints: [entry], target: "bun", plugins: [plugin] });
    assert.equal(result.success, true, result.logs.map(String).join("\n"));
    const output = join(temporary, "bundle.mjs");
    await writeFile(output, await result.outputs[0].text());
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
  await writeFile(dependency, "export let value() -> number = { 43 }\n");
  await bundle([43, 43, 7, 8]);
  await runtime([43, 7, 8]);
  await writeFile(module, "export let answer() -> number = { 44 }\n");
  await bundle([44, 44, 7, 8]);
  await runtime([44, 7, 8]);
  await writeFile(module, "export let answer( -> = {\n");
  let diagnostics = "";
  try {
    const result = await Bun.build({ entrypoints: [entry], target: "bun", plugins: [plugin], throw: false });
    assert.equal(result.success, false, "Invalid Floe must fail the bundle");
    diagnostics = result.logs.map(String).join("\n");
  } catch (error) {
    diagnostics = String(error);
  }
  assert.match(diagnostics, /answer\.fl/, "Bundle errors must retain compiler diagnostics and source filename");
  const failed = Bun.spawn([bun, runner], { cwd: temporary, stdout: "pipe", stderr: "pipe" });
  const [stderr, status] = await Promise.all([new Response(failed.stderr).text(), failed.exited]);
  assert.notEqual(status, 0, "Invalid Floe must fail runtime import");
  assert.match(stderr, /answer\.fl/);
  // A failure must not poison subsequent builds.
  await writeFile(module, "export let answer() -> number = { 45 }\n");
  await bundle([45, 45, 7, 8]);
  console.log("Bun runtime, builds, precedence, root discovery, rebuilds and diagnostics passed");
} finally {
  await rm(temporary, { recursive: true, force: true });
}
