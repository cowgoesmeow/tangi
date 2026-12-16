import assert from "node:assert/strict";
import { mkdtemp, mkdir, writeFile, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { rolldown, watch, type RolldownWatcher } from "rolldown";
import { build } from "tsdown";
import floe from "./src/index.ts";

const root = await mkdtemp(join(tmpdir(), "floe-rolldown-smoke-"));
const compiler = process.env.FLOE_COMPILER ?? "floe";
let watcher: RolldownWatcher | undefined;
try {
  await mkdir(join(root, "src"));
  await writeFile(join(root, "package.json"), '{"type":"module"}');
  await writeFile(join(root, "src/main.ts"), 'export { answer } from "./answer"; export { doubled } from "./mixed";');
  await writeFile(join(root, "src/mixed.ts"), 'import { answer } from "./answer.fl"; export const doubled = () => answer() * 2;');
  await writeFile(join(root, "src/answer.fl"), 'import { value } from "./value"\nexport let answer() -> number = { value() }\n');
  const dependency = join(root, "src/value.fl");
  await writeFile(dependency, 'export let value() -> number = { 42 }\n');
  await writeFile(join(root, "src/view.fl"), 'export let View() -> JSX.Element = { <div>Floe JSX smoke</div> }\n');
  const input = { main: join(root, "src/main.ts"), view: join(root, "src/view.fl") };
  const bundle = await rolldown({ input, plugins: [floe({ compiler })], external: ["react/jsx-runtime"] });
  const { output } = await bundle.generate({ format: "esm", sourcemap: true });
  await bundle.close();
  const chunks = output.filter((item) => item.type === "chunk");
  assert.ok(chunks.some((chunk) => chunk.code.includes("Floe JSX smoke")), "native TSX lowering");
  assert.ok(chunks.some((chunk) => chunk.map?.sources.some((source) => source.endsWith("answer.fl"))), "Floe source maps");
  const outDir = join(root, "dist");
  await build({ cwd: root, entry: [input.main], outDir, outputOptions: { entryFileNames: "[name].js" }, plugins: [floe({ compiler })], dts: false, sourcemap: true, logLevel: "silent" });
  // The generated bundle lives in a fresh runtime-selected temporary directory.
  const module = await import(pathToFileURL(join(outDir, "main.js")).href);
  assert.equal(module.answer(), 42);
  assert.equal(module.doubled(), 84);

  const watched = join(root, "watched.js");
  let builds = 0;
  let resolveBuild: (() => void) | undefined;
  let rejectBuild: ((error: unknown) => void) | undefined;
  const nextBuild = () => {
    const { promise, resolve, reject } = Promise.withResolvers<void>();
    const timer = setTimeout(() => reject(new Error("Rolldown watch timed out")), 10_000);
    resolveBuild = () => { clearTimeout(timer); resolve(); };
    rejectBuild = (error) => { clearTimeout(timer); reject(error); };
    return promise;
  };
  const first = nextBuild();
  watcher = watch({ input: input.main, plugins: [floe({ compiler })], output: { file: watched, format: "esm" } });
  watcher.on("event", async (event) => {
    if (event.code === "ERROR") rejectBuild?.(event.error);
    if (event.code === "BUNDLE_END") {
      await event.result.close();
      builds++;
      resolveBuild?.();
    }
  });
  await first;
  const changed = nextBuild();
  await writeFile(dependency, 'export let value() -> number = { 43 }\n');
  await changed;
  assert.ok(builds >= 2);
  assert.match(await readFile(watched, "utf8"), /43/, "dependency edit reaches output");
  await watcher.close();
  watcher = undefined;
  await writeFile(join(root, "src/answer.fl"), "export let answer( = {\n");
  await assert.rejects(async () => {
    const broken = await rolldown({ input: input.main, plugins: [floe({ compiler })] });
    try { await broken.generate({ format: "esm" }); } finally { await broken.close(); }
  }, /answer\.fl/);
  console.log("Rolldown/tsdown smoke passed: mixed imports, compiler resolutions, TSX, maps, dependency watch, diagnostics");
} finally {
  await watcher?.close();
  await rm(root, { recursive: true, force: true });
}
