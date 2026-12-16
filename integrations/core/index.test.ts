import { test, expect } from "bun:test";
import { mkdtemp, writeFile, chmod, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { compileModule } from "./src/index";

test("module protocol retains source resolutions and accepts older compilers", async () => {
  const root = await mkdtemp(join(tmpdir(), "floe-core-protocol-"));
  try {
    const compiler = join(root, "compiler");
    const target = join(root, "packages/library/src/index.fl");
    const payload = join(root, "module.json");
    await writeFile(compiler, `#!${process.execPath}\nconsole.log(await Bun.file(${JSON.stringify(payload)}).text());\n`);
    await chmod(compiler, 0o755);
    const module = { version: 1, code: 'import { value } from "@library";', dependencies: [target] };
    await writeFile(payload, JSON.stringify({ ...module, resolutions: { "@library": target } }));
    const compiled = await compileModule("entry.fl", root, { compiler });
    expect(compiled.resolutions).toEqual({ "@library": target });
    expect(compiled.dependencies).toEqual([target]);
    expect(compiled.code).toBe(module.code);
    await writeFile(payload, JSON.stringify(module));
    expect((await compileModule("entry.fl", root, { compiler })).resolutions).toEqual({});
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
