import { test, expect } from "bun:test";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import * as esbuild from "esbuild";
import floe from "../esbuild-plugin/src/index";
import { createModuleHost, loadModule } from "./src/index";

const compiler = process.env.FLOE_BIN;
test.skipIf(!compiler)("real module host coalesces, rereads dependencies, retries diagnostics and restarts after close", async () => {
  const root = await mkdtemp(join(tmpdir(), "floe-session-"));
  const host = createModuleHost();
  const options = { compiler: resolve(compiler!) };
  try {
    await writeFile(join(root, "package.json"), '{"name":"session-fixture"}');
    await writeFile(join(root, "dep.fl"), "export const value = 1\n");
    await writeFile(join(root, "main.fl"), 'import { value } from "./dep"\nexport const answer = value + 1\n');
    const results = await Promise.all(Array.from({ length: 8 }, () => host.loadModule("main.fl", root, options)));
    expect(results.every(result => result === results[0])).toBe(true);
    expect(results[0].code).toContain("answer");
    expect(results[0].dependencies).toContain(join(root, "dep.fl"));
    await writeFile(join(root, "dep.fl"), 'export const value = "changed"\n');
    const changed = await host.loadModule("dep.fl", root, options);
    expect(changed.code).toContain('"changed"');
    await writeFile(join(root, "main.fl"), "export const =\n");
    await expect(host.loadModule("main.fl", root, options)).rejects.toThrow("expected identifier");
    await expect(host.loadModule("main.fl", root, options)).rejects.toThrow(join(root, "main.fl"));
    await writeFile(join(root, "other.fl"), "export const missing = unknown_value\n");
    const otherError = await host.loadModule("other.fl", root, options).catch(error => String(error));
    expect(otherError).toContain("unknown_value");
    expect(otherError).not.toContain("expected identifier");
    await writeFile(join(root, "main.fl"), "export const recovered = 42\n");
    expect((await host.loadModule("main.fl", root, options)).code).toContain("recovered");
    host.close();
    expect((await host.loadModule("main.fl", root, options)).code).toBe((await loadModule("main.fl", root, options)).code);
  } finally {
    host.close();
    await rm(root, { recursive: true, force: true });
  }
});


test.skipIf(!compiler)("esbuild host rebuild sees imported Floe edits and recovers after failure", async () => {
  const root = await mkdtemp(join(tmpdir(), "floe-esbuild-session-"));
  let context: esbuild.BuildContext | undefined;
  try {
    await writeFile(join(root, "package.json"), '{"name":"esbuild-session-fixture"}');
    await writeFile(join(root, "main.fl"), 'import { value } from "./dep"\nexport const answer = value\n');
    await writeFile(join(root, "dep.fl"), "export const value = 1\n");
    context = await esbuild.context({
      absWorkingDir: root, entryPoints: ["main.fl"], bundle: true, write: false,
      format: "esm", logLevel: "silent",
      plugins: [floe({ root, compiler: resolve(compiler!) })],
    });
    expect((await context.rebuild()).outputFiles![0].text).toContain("value = 1");
    await writeFile(join(root, "dep.fl"), "export const value = 27\n");
    expect((await context.rebuild()).outputFiles![0].text).toContain("value = 27");
    await writeFile(join(root, "dep.fl"), "export const =\n");
    await expect(context.rebuild()).rejects.toThrow();
    await writeFile(join(root, "dep.fl"), "export const value = 35\n");
    expect((await context.rebuild()).outputFiles![0].text).toContain("value = 35");
  } finally {
    await context?.dispose();
    await rm(root, { recursive: true, force: true });
  }
});

test.skipIf(!compiler)("worker roots and runtime targets remain isolated across concurrent requests", async () => {
  const roots = await Promise.all([0, 1].map(() => mkdtemp(join(tmpdir(), "floe-isolation-"))));
  const host = createModuleHost();
  const options = { compiler: resolve(compiler!) };
  try {
    for (const [index, root] of roots.entries()) {
      await writeFile(join(root, "package.json"), "{}");
      await writeFile(join(root, "floe.jsonc"), '{"environments":{"web":"browser","server":"es"}}');
      await writeFile(join(root, "only.web.fl"), `export const rootValue = ${index + 71}\n`);
    }
    const client = { ...options, platform: "client" as const };
    const server = { ...options, platform: "ssr" as const };
    const results = await Promise.all(roots.map(root => host.loadModule("only.web.fl", root, client)));
    expect(results[0].code).toContain("71");
    expect(results[1].code).toContain("72");
    await expect(host.loadModule("only.web.fl", roots[0], server)).rejects.toThrow();
    expect((await host.loadModule("only.web.fl", roots[0], client)).code).toContain("71");
    await writeFile(join(roots[0], "floe.jsonc"), '{"environments":');
    await expect(host.loadModule("only.web.fl", roots[0], client)).rejects.toThrow();
  } finally {
    host.close();
    await Promise.all(roots.map(root => rm(root, { recursive: true, force: true })));
  }
});