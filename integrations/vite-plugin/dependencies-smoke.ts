import assert from "node:assert/strict";
import { mkdtemp, mkdir, writeFile, appendFile, symlink, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer, type ViteDevServer } from "vite";
import floe from "./dist/index.js";

// Run after building core, the plugin and CLI, with floe on PATH.
// Compiler-only inputs have no JavaScript import edges in Vite's graph.
const workspace = await mkdtemp(join(tmpdir(), "floe-vite-dependencies-"));
const root = join(workspace, "packages/example app");
const library = join(workspace, "packages/library");
let server: ViteDevServer | undefined;
try {
  await mkdir(join(root, "node_modules/@fixture"), { recursive: true });
  await mkdir(library, { recursive: true });
  const manifest = join(workspace, "package.json");
  const lock = join(workspace, "bun.lock");
  const config = join(root, "tsconfig.json");
  const baseConfig = join(workspace, "tsconfig.base.json");
  const packageFile = join(root, "package.json");
  const declaration = join(library, "index.d.ts");
  const libraryManifest = join(library, "package.json");
  await writeFile(manifest, JSON.stringify({ private: true, workspaces: ["packages/*"] }));
  await writeFile(lock, JSON.stringify({ lockfileVersion: 1, workspaces: {} }));
  await writeFile(packageFile, JSON.stringify({ type: "module", dependencies: { "@fixture/library": "workspace:*" } }));
  await writeFile(baseConfig, JSON.stringify({ compilerOptions: { strict: true } }));
  await writeFile(config, JSON.stringify({ extends: "../../tsconfig.base.json" }));
  await writeFile(libraryManifest, JSON.stringify({ name: "@fixture/library", type: "module", exports: { ".": { types: "./index.d.ts", import: "./index.js" } } }));
  await writeFile(join(library, "index.js"), "export const value = () => 42;\n");
  await writeFile(declaration, "export declare function value(): number;\n");
  await symlink(library, join(root, "node_modules/@fixture/library"), "dir");
  await mkdir(join(root, "src"));
  await writeFile(join(root, "floe.jsonc"), '{"runtime":"browser"}');
  await writeFile(join(root, "src/nested.fl"), "export let title() -> string = { document.title }\n");
  const source = join(root, "entry.fl");
  const good = 'import trusted { value } from "@fixture/library"\nexport let answer() -> number = { value() }\n';
  await writeFile(source, good);
  let onUpdate: ((file: string) => void) | undefined;
  const observer = { name: "observe-hmr", handleHotUpdate({ file }: { file: string }) { onUpdate?.(file); } };
  const firstFailure = join(root, "broken.fl");
  await writeFile(firstFailure, "export let broken( = {\n");
  // Wait for stable saves so a fast parse failure and repair aren't collapsed
  // into a single change event by the filesystem watcher's throttle.
  server = await createServer({
    root, configFile: false, plugins: [floe(), observer], logLevel: "silent",
    server: { port: 0, watch: { awaitWriteFinish: { stabilityThreshold: 80, pollInterval: 10 } } },
  });
  await server.listen();
  // Missing intermediate configs must be watched without becoming JS imports.
  assert.ok((await server.transformRequest("/src/nested.fl"))?.code.includes("document.title"));
  async function transform() {
    const result = await server!.transformRequest("/entry.fl");
    assert.ok(result?.code.includes("answer"));
    assert.ok(result.map?.sources.some((file) => file.endsWith("entry.fl")), "HMR must preserve Floe maps");
    return result;
  }
  async function edit(file: string, change: () => Promise<void>, importer = source) {
    const module = server!.moduleGraph.getModuleById(importer);
    const cached = module?.transformResult;
    const invalidated = Promise.withResolvers<void>();
    const timeout = setTimeout(() => invalidated.reject(new Error(`HMR did not process ${file}`)), 10_000);
    onUpdate = (changed) => {
      if (changed === file) invalidated.resolve();
    };
    try {
      await change();
      await invalidated.promise;
      if (cached) assert.notEqual(module?.transformResult, cached, `stale transform after ${file}`);
    } finally {
      clearTimeout(timeout);
      onUpdate = undefined;
    }
  }
  await transform();
  for (const file of [declaration, config, baseConfig, packageFile, lock, manifest, libraryManifest]) {
    await edit(file, () => appendFile(file, "\n"));
    await transform();
  }
  await edit(declaration, () => writeFile(declaration, "export declare function value(): string;\n"));
  await assert.rejects(() => server!.transformRequest("/entry.fl"), { message: /Floe compilation failed[\s\S]*expected return type/ });
  await edit(declaration, () => writeFile(declaration, "export declare function value(): number;\n"));
  await transform();
  // Source failures must also recover without recreating the dev server.
  await edit(source, () => writeFile(source, "export let answer( = {\n"));
  await assert.rejects(() => server!.transformRequest("/entry.fl"), { message: /Floe compilation failed/ });
  await edit(source, () => writeFile(source, good));
  await transform();
  // Cover a module whose very first compile failed (no dependency metadata).
  await assert.rejects(() => server!.transformRequest("/broken.fl"), { message: /Floe compilation failed/ });
  await edit(firstFailure, () => writeFile(firstFailure, "export let broken() -> number = { 7 }\n"), firstFailure);
  assert.ok((await server.transformRequest("/broken.fl"))?.code.includes("broken"));
  console.log("Vite dependency smoke passed: declarations, configs, locks, workspace metadata, errors, recovery, maps");
} finally {
  await server?.close();
  await rm(workspace, { recursive: true, force: true });
}
