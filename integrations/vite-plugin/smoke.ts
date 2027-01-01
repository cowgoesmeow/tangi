import assert from "node:assert/strict";
import { mkdtemp, mkdir, writeFile, rm, symlink } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { build, createServer, type ViteDevServer } from "vite";
import tangi from "./dist/index.js";

// Run after building core and this package, with tangi on PATH.
// This is a real out-of-tree project; nothing depends on the shell's cwd.
const root = await mkdtemp(join(tmpdir(), "tangi-vite-smoke-"));
let server: ViteDevServer | undefined;
try {
  await mkdir(join(root, "src"));
  await writeFile(join(root, "package.json"), JSON.stringify({ type: "module" }));
  await writeFile(join(root, "index.html"), '<script type="module" src="/src/main.ts"></script>');
  await writeFile(join(root, "src/main.ts"), 'import { answer } from "./answer"; import { doubled } from "./mixed"; console.log(answer(), doubled());');
  await writeFile(join(root, "src/mixed.ts"), 'import { answer } from "./answer.tg"; export const doubled = () => answer() * 2;');
  const dependency = join(root, "src/value.tg");
  const answer = join(root, "src/answer.tg");
  await writeFile(dependency, "export fn value(): number { 42 }\n");
  await writeFile(answer, 'import { value } from "./value"\nexport fn answer(): number { value() }\n');
  await writeFile(join(root, "src/view.tg"), 'export fn View(): JSX.Element { <div>Tangi JSX smoke</div> }\n');
  await writeFile(join(root, "src/edge.ts"), `export class DomainError extends Error {}
let calls = 0;
export function failure(): Error { return new DomainError("mixed"); }
export function tick(): number { return ++calls; }
`);
  await writeFile(join(root, "src/identity.tg"), 'import { failure, tick } from "./edge"\nexport fn failureFromTangi(): Error { failure() }\nexport fn tickFromTangi(): number { tick() }\n');
  const config = { root, configFile: false as const, plugins: [tangi()], logLevel: "silent" as const };
  server = await createServer({ ...config, server: { port: 0 } });
  await server.listen();
  const transformed = await server.transformRequest("/src/answer.tg");
  assert.ok(transformed?.code.includes("answer"));
  assert.ok(transformed.map?.sources.some((source) => source.includes("answer.tg")), "map must point back to Tangi");
  assert.ok(!transformed.code.includes("export fn answer"), "Tangi syntax must be compiled");
  const mixed = await server.ssrLoadModule("/src/mixed.ts");
  assert.equal(mixed.doubled(), 84, "TypeScript and extensionless Tangi resolution");
  const edge = await server.ssrLoadModule("/src/edge.ts");
  const identity = await server.ssrLoadModule("/src/identity.tg");
  assert.ok(identity.failureFromTangi() instanceof edge.DomainError, "direct .tg imports must retain the host class");
  assert.equal(identity.tickFromTangi(), 1);
  assert.equal(edge.tick(), 2, "direct .tg imports must share host singleton state");
  const raw = await server.transformRequest("/src/answer.tg?raw");
  assert.ok(raw?.code.includes("export fn answer"), "raw imports must remain raw");

  // Observe Vite's own watcher and HMR processing, including compiler-only
  // dependencies, rather than calling our hooks or invalidating by hand.
  const module = server.moduleGraph.getModuleById(answer);
  assert.ok(module);
  const invalidation = Promise.withResolvers<void>();
  const timeout = setTimeout(() => {
    clearInterval(timer);
    invalidation.reject(new Error("dependency edit did not invalidate Tangi importer"));
  }, 10_000);
  const timer = setInterval(() => {
    if (module.transformResult === null) {
      clearInterval(timer);
      clearTimeout(timeout);
      invalidation.resolve();
    }
  }, 20);
  await writeFile(dependency, "export fn value(): number { 43 }\n");
  await invalidation.promise;
  assert.equal((await server.ssrLoadModule("/src/mixed.ts")).doubled(), 86);
  const sourceEdit = Promise.withResolvers<void>();
  const sourceTimeout = setTimeout(() => sourceEdit.reject(new Error("source edit was not observed")), 10_000);
  server.watcher.on("change", function changed(file) {
    if (file !== answer) return;
    server!.watcher.off("change", changed);
    clearTimeout(sourceTimeout);
    sourceEdit.resolve();
  });
  await writeFile(answer, "export fn answer(): number { 47 }\n");
  await sourceEdit.promise;
  await server.close();
  server = undefined;
  const output = await build({
    ...config,
    build: {
      write: false,
      sourcemap: true,
      minify: false,
      rollupOptions: {
        preserveEntrySignatures: "strict",
        input: { main: join(root, "src/main.ts"), view: join(root, "src/view.tg") },
        external: ["react/jsx-runtime"],
      },
    },
  });
  const outputs = (Array.isArray(output) ? output : [output]).flatMap((bundle) => "output" in bundle ? bundle.output : []);
  const chunks = outputs.filter((item) => item.type === "chunk");
  assert.ok(chunks.some((chunk) => chunk.code.includes("47")), "production build must see source edits");
  assert.ok(chunks.some((chunk) => chunk.code.includes("Tangi JSX smoke")), "production must lower JSX");
  assert.ok(chunks.some((chunk) => chunk.map?.sources.some((source) => source.endsWith("answer.tg"))), "production maps must retain Tangi sources");
  await writeFile(answer, "export fn answer( = {\n");
  server = await createServer(config);
  await assert.rejects(() => server!.transformRequest("/src/answer.tg"), {
    message: /Tangi compilation failed[\s\S]*answer\.tg/,
  });
  await server.close();
  server = undefined;

  await writeFile(join(root, "tangi.jsonc"), `{
    // The same import must resolve independently for both requests.
    "environments": { "web": "browser", "server": "es" }
  }`);
  const peer = join(root, "peer");
  await mkdir(peer);
  await mkdir(join(root, "node_modules"), { recursive: true });
  await symlink(peer, join(root, "node_modules", "runtime-peer"), "dir");
  await writeFile(join(peer, "package.json"), JSON.stringify({
    name: "runtime-peer", type: "module", exports: { ".": { browser: "./web.ts", default: "./server.ts" } },
  }));
  await writeFile(join(peer, "web.ts"), 'export const side = "web";');
  await writeFile(join(peer, "server.ts"), 'export const side = "server";');
  await writeFile(answer, 'import { side } from "runtime-peer"\nexport fn answer(): string { side }\n');
  server = await createServer({ ...config, server: { port: 0 }, optimizeDeps: { exclude: ["runtime-peer"] } });
  await server.listen();
  const client = await server.transformRequest("/src/answer.tg");
  assert.ok(client?.code.includes("/peer/web.ts"), client?.code);
  assert.equal((await server.ssrLoadModule("/src/answer.tg")).answer(), "server");
  await writeFile(join(root, "src/private.server.tg"), "export const secret = 123\n");
  await assert.rejects(() => server!.transformRequest("/src/private.server.tg"), { message: /unavailable for client/ });
  assert.equal((await server.ssrLoadModule("/src/private.server.tg")).secret, 123);
  console.log("Vite smoke passed: root, maps, mixed imports, HMR, JSX, production, diagnostics, client and SSR");
} finally {
  await server?.close();
  await rm(root, { recursive: true, force: true });
}
