import { test, expect } from "bun:test";
import { mkdtemp, writeFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import * as esbuild from "esbuild";
import tangi from "../esbuild-plugin/src/index";
import { createModuleHost, loadModule } from "./src/index";

const compiler = process.env.TANGI_BIN;
test.skipIf(!compiler)("real module host coalesces, rereads dependencies, retries diagnostics and restarts after close", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-session-"));
  const host = createModuleHost();
  const options = { compiler: resolve(compiler!) };
  try {
    await writeFile(join(root, "package.json"), '{"name":"session-fixture"}');
    await writeFile(join(root, "dep.tg"), "export const value = 1\n");
    await writeFile(join(root, "main.tg"), 'import { value } from "./dep"\nexport const answer = value + 1\n');
    const results = await Promise.all(Array.from({ length: 8 }, () => host.loadModule("main.tg", root, options)));
    expect(results.every(result => result === results[0])).toBe(true);
    expect(results[0].code).toContain("answer");
    expect(results[0].dependencies).toContain(join(root, "dep.tg"));
    await writeFile(join(root, "dep.tg"), 'export const value = "changed"\n');
    const changed = await host.loadModule("dep.tg", root, options);
    expect(changed.code).toContain('"changed"');
    await writeFile(join(root, "main.tg"), "export const =\n");
    await expect(host.loadModule("main.tg", root, options)).rejects.toThrow("expected identifier");
    await expect(host.loadModule("main.tg", root, options)).rejects.toThrow(join(root, "main.tg"));
    await writeFile(join(root, "other.tg"), "export const missing = unknown_value\n");
    const otherError = await host.loadModule("other.tg", root, options).catch(error => String(error));
    expect(otherError).toContain("unknown_value");
    expect(otherError).not.toContain("expected identifier");
    await writeFile(join(root, "main.tg"), "export const recovered = 42\n");
    expect((await host.loadModule("main.tg", root, options)).code).toContain("recovered");
    host.close();
    expect((await host.loadModule("main.tg", root, options)).code).toBe((await loadModule("main.tg", root, options)).code);
  } finally {
    host.close();
    await rm(root, { recursive: true, force: true });
  }
});


test.skipIf(!compiler)("esbuild host rebuild sees imported Tangi edits and recovers after failure", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-esbuild-session-"));
  let context: esbuild.BuildContext | undefined;
  try {
    await writeFile(join(root, "package.json"), '{"name":"esbuild-session-fixture"}');
    await writeFile(join(root, "main.tg"), 'import { value } from "./dep"\nexport const answer = value\n');
    await writeFile(join(root, "dep.tg"), "export const value = 1\n");
    context = await esbuild.context({
      absWorkingDir: root, entryPoints: ["main.tg"], bundle: true, write: false,
      format: "esm", logLevel: "silent",
      plugins: [tangi({ root, compiler: resolve(compiler!) })],
    });
    expect((await context.rebuild()).outputFiles![0].text).toContain("value = 1");
    await writeFile(join(root, "dep.tg"), "export const value = 27\n");
    expect((await context.rebuild()).outputFiles![0].text).toContain("value = 27");
    await writeFile(join(root, "dep.tg"), "export const =\n");
    await expect(context.rebuild()).rejects.toThrow();
    await writeFile(join(root, "dep.tg"), "export const value = 35\n");
    expect((await context.rebuild()).outputFiles![0].text).toContain("value = 35");
  } finally {
    await context?.dispose();
    await rm(root, { recursive: true, force: true });
  }
});

test.skipIf(!compiler)("worker roots and runtime targets remain isolated across concurrent requests", async () => {
  const roots = await Promise.all([0, 1].map(() => mkdtemp(join(tmpdir(), "tangi-isolation-"))));
  const host = createModuleHost();
  const options = { compiler: resolve(compiler!) };
  try {
    for (const [index, root] of roots.entries()) {
      await writeFile(join(root, "package.json"), "{}");
      await writeFile(join(root, "tangi.jsonc"), '{"environments":{"web":"browser","server":"es"}}');
      await writeFile(join(root, "only.web.tg"), `export const rootValue = ${index + 71}\n`);
    }
    const client = { ...options, platform: "client" as const };
    const server = { ...options, platform: "ssr" as const };
    const results = await Promise.all(roots.map(root => host.loadModule("only.web.tg", root, client)));
    expect(results[0].code).toContain("71");
    expect(results[1].code).toContain("72");
    await expect(host.loadModule("only.web.tg", roots[0], server)).rejects.toThrow();
    expect((await host.loadModule("only.web.tg", roots[0], client)).code).toContain("71");
    await writeFile(join(roots[0], "tangi.jsonc"), '{"environments":');
    await expect(host.loadModule("only.web.tg", roots[0], client)).rejects.toThrow();
  } finally {
    host.close();
    await Promise.all(roots.map(root => rm(root, { recursive: true, force: true })));
  }
});