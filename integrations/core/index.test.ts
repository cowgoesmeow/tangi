import { test, expect } from "bun:test";
import { mkdtemp, writeFile, chmod, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { compileModule, resolveTangiFile } from "./src/index";

test("module protocol retains source resolutions and accepts older compilers", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-core-protocol-"));
  try {
    const compiler = join(root, "compiler");
    const target = join(root, "packages/library/src/index.tg");
    const payload = join(root, "module.json");
    await writeFile(compiler, `#!${process.execPath}\nconsole.log(await Bun.file(${JSON.stringify(payload)}).text());\n`);
    await chmod(compiler, 0o755);
    const module = { version: 1, code: 'import { value } from "@library";', dependencies: [target] };
    await writeFile(payload, JSON.stringify({ ...module, resolutions: { "@library": target } }));
    const compiled = await compileModule("entry.tg", root, { compiler });
    expect(compiled.resolutions).toEqual({ "@library": target });
    expect(compiled.dependencies).toEqual([target]);
    expect(compiled.code).toBe(module.code);
    await writeFile(payload, JSON.stringify(module));
    expect((await compileModule("entry.tg", root, { compiler })).resolutions).toEqual({});
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("module target flags remain optional and preserve explicit environments", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-core-target-"));
  try {
    const compiler = join(root, "compiler");
    await writeFile(compiler, `#!${process.execPath}\nconsole.log(JSON.stringify({version:1,code:JSON.stringify(process.argv.slice(2)),dependencies:[]}));\n`);
    await chmod(compiler, 0o755);
    const args = async (options = {}) => JSON.parse((await compileModule("entry.tg", root, { compiler, ...options })).code);
    expect(await args()).toEqual(["build", "--module-json", join(root, "entry.tg")]);
    for (const platform of ["client", "ssr", "bun"]) {
      expect(await args({ platform, environment: "web.production" })).toEqual([
        "build", "--module-json", "--platform", platform, "--environment", "web.production", join(root, "entry.tg"),
      ]);
    }
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("dotted Tangi stems resolve without stealing native modules", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-core-resolve-"));
  try {
    const stem = join(root, "widget.client");
    await writeFile(stem + ".tg", "");
    expect(resolveTangiFile(stem)).toEqual({ path: stem + ".tg" });
    await writeFile(stem + ".tsx", "");
    expect(resolveTangiFile(stem)).toBeUndefined();
    expect(resolveTangiFile(stem + ".tg")).toEqual({ path: stem + ".tg" });
    expect(resolveTangiFile(join(root, "absent.client"))).toBeUndefined();
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
