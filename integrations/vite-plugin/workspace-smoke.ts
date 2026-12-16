import assert from "node:assert/strict";
import { mkdtemp, mkdir, writeFile, symlink, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { build, createServer, type ViteDevServer } from "vite";
import floe from "./dist/index.js";

// Run after building core, this package and the CLI, with floe on PATH.
const workspace = await mkdtemp(join(tmpdir(), "floe-vite-workspace-"));
const root = join(workspace, "packages/app");
const library = join(workspace, "packages/library");
let server: ViteDevServer | undefined;
try {
  await mkdir(join(root, "node_modules/@fixture"), { recursive: true });
  await mkdir(join(library, "src"), { recursive: true });
  await writeFile(join(workspace, "package.json"), JSON.stringify({ private: true, workspaces: ["packages/*"] }));
  await writeFile(join(root, "package.json"), JSON.stringify({ type: "module", dependencies: { "@fixture/library": "workspace:*" } }));
  await writeFile(join(library, "package.json"), JSON.stringify({
    name: "@fixture/library", type: "module",
    exports: {
      ".": { floe: "./src/index.fl", types: "./dist/index.d.ts", import: "./dist/index.js" },
      "./extra": { source: "./src/extra.ts", import: "./dist/extra.js" },
    },
  }));
  await symlink(library, join(root, "node_modules/@fixture/library"), "dir");
  await writeFile(join(root, "tsconfig.json"), JSON.stringify({ compilerOptions: {
    baseUrl: ".", paths: { "@local/*": ["../library/src/*"] },
  } }));
  const source = join(library, "src/index.fl");
  await writeFile(source, "export let value() -> number = { 40 }\n");
  await writeFile(join(library, "src/extra.ts"), "export function extra(): number { return 2; }\n");
  await writeFile(join(library, "src/alias.ts"), "export function alias(): number { return 3; }\n");
  await writeFile(join(root, "entry.fl"), 'import { value } from "@fixture/library"\nimport trusted { extra } from "@fixture/library/extra"\nimport trusted { alias } from "@local/alias"\nexport let answer() -> number = { value() + extra() + alias() }\n');
  await writeFile(join(root, "main.ts"), 'import { answer } from "./entry.fl"; import { value } from "@fixture/library"; export const result = () => answer() + value();\n');
  const config = { root, configFile: false as const, plugins: [floe()], logLevel: "silent" as const };
  server = await createServer(config);
  await server.listen();
  assert.equal((await server.ssrLoadModule("/main.ts")).result(), 85, "Floe bare imports, TS subpaths, aliases and direct TS consumers must use workspace source");
  await server.transformRequest("/entry.fl");
  const importer = server.moduleGraph.getModuleById(join(root, "entry.fl"));
  assert.ok(importer);
  const invalidated = Promise.withResolvers<void>();
  const timeout = setTimeout(() => {
    clearInterval(timer);
    invalidated.reject(new Error("workspace source edit did not invalidate its Floe importer"));
  }, 10_000);
  const timer = setInterval(() => {
    if (importer.transformResult === null) {
      clearInterval(timer);
      clearTimeout(timeout);
      invalidated.resolve();
    }
  }, 20);
  await writeFile(source, "export let value() -> number = { 41 }\n");
  await invalidated.promise;
  assert.equal((await server.ssrLoadModule("/main.ts")).result(), 87, "workspace HMR must compile fresh source");
  await server.close();
  server = undefined;
  const installed = join(root, "node_modules/@fixture/packed");
  await mkdir(join(installed, "dist"), { recursive: true });
  await writeFile(join(installed, "package.json"), JSON.stringify({
    name: "@fixture/packed", type: "module",
    exports: { ".": { floe: "./src/index.fl", import: "./dist/index.js" } },
  }));
  await writeFile(join(installed, "dist/index.js"), 'export const packed = "packed-only";');
  await writeFile(join(root, "main.ts"), 'export { answer } from "./entry.fl"; export { packed } from "@fixture/packed";');
  const output = await build({ ...config, build: {
    write: false, minify: false,
    rollupOptions: { input: join(root, "main.ts"), preserveEntrySignatures: "strict" },
  } });
  const outputs = (Array.isArray(output) ? output : [output]).flatMap((bundle) => "output" in bundle ? bundle.output : []);
  const code = outputs.filter((item) => item.type === "chunk").map((chunk) => chunk.code).join("\n");
  assert.ok(code.includes("41"), "production must bundle linked Floe source without dist artifacts");
  assert.ok(code.includes("packed-only"), "installed packages must use their shipped JS");
  assert.ok(!code.includes("@local/alias"), "compiler aliases must resolve through Vite");
  console.log("Vite workspace smoke passed: linked exports, subpaths, aliases, TS consumers, HMR, production");
} finally {
  await server?.close();
  await rm(workspace, { recursive: true, force: true });
}
