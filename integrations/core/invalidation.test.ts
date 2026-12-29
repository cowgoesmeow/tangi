import { test, expect } from "bun:test";
import { watch, type FSWatcher } from "node:fs";
import { mkdtemp, writeFile, chmod, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createModuleHost } from "./src/index";

test("invalidation and close/reopen preserve the identity of newer in-flight loads", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-host-boundary-"));
  const host = createModuleHost();
  const watchers: FSWatcher[] = [];
  const marker = (name: string) => new Promise<void>(resolve => {
    const watcher = watch(root, (_, file) => {
      if (file === name) { watcher.close(); resolve(); }
    });
    watchers.push(watcher);
  });
  const file = join(root, "entry.tg");
  const compiler = join(root, "compiler");
  try {
    await writeFile(compiler, `#!${process.execPath}
import { createInterface } from "node:readline";
import { watch } from "node:fs";
for await (const line of createInterface({input:process.stdin})) {
  const code = await Bun.file(JSON.parse(line)).text();
  const released = new Promise(resolve => {
    const watcher = watch(${JSON.stringify(root)}, (_, name) => {
      if (name === "release-" + code) { watcher.close(); resolve(); }
    });
  });
  await Bun.write(${JSON.stringify(root)} + "/ready-" + code, "");
  await released;
  console.log(JSON.stringify({result:{version:1,code,dependencies:[],resolutions:{}}}));
}
`);
    await chmod(compiler, 0o755);
    const load = () => host.loadModule(file, root, { compiler });
    await writeFile(file, "old");
    const oldReady = marker("ready-old");
    const old = load();
    await oldReady;
    host.invalidate();
    await writeFile(file, "new");
    const newReady = marker("ready-new");
    const current = load();
    await writeFile(join(root, "release-old"), "");
    expect((await old).code).toBe("old");
    await newReady;
    const joined = load();
    await writeFile(join(root, "release-new"), "");
    expect(await joined).toBe(await current);

    await writeFile(file, "closing");
    const closingReady = marker("ready-closing");
    const closing = load().catch(error => error);
    await closingReady;
    await writeFile(file, "reopened");
    host.close();
    const reopenedReady = marker("ready-reopened");
    const reopened = load();
    expect(await closing).toBeInstanceOf(Error);
    await reopenedReady;
    const rejoined = load();
    await writeFile(join(root, "release-reopened"), "");
    expect(await rejoined).toBe(await reopened);
    expect((await reopened).code).toBe("reopened");
  } finally {
    host.close();
    for (const watcher of watchers) watcher.close();
    await rm(root, { recursive: true, force: true });
  }
});
