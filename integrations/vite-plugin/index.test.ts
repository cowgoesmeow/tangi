import { expect, test } from "bun:test";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { watch, type FSWatcher } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import tangi from "./src/index";

// Exercise the plugin boundary without coupling to Vite's version-specific hook types.
function hook(plugin: object, name: string) {
  const value = (plugin as Record<string, unknown>)[name];
  if (typeof value !== "function") throw new Error(`Missing hook ${name}`);
  return (context: object, ...args: unknown[]) => Reflect.apply(value, context, args);
}

test("client and server compilation, resolutions, failures and HMR stay isolated", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-vite-environments-"));
  try {
    const compiler = join(root, "compiler");
    const failure = join(root, "fail-server");
    await writeFile(compiler, `#!${process.execPath}
const args = process.argv.slice(2);
const platform = args[args.indexOf('--platform') + 1];
const env = args.includes('--environment') ? args[args.indexOf('--environment') + 1] : 'inferred';
import { createInterface } from "node:readline";
for await (const line of createInterface({input:process.stdin})) {
if (platform === 'ssr' && await Bun.file(${JSON.stringify(failure)}).exists()) {
  console.log(JSON.stringify({error:"rejected server edit"}));
} else {
console.log(JSON.stringify({result:{version:1,code:platform + ':' + env,dependencies:[${JSON.stringify(root)} + '/' + platform + '.tg'],resolutions:{'./dep.js':${JSON.stringify(root)} + '/' + platform + '.tg'}}}));
}
}
`);
    await chmod(compiler, 0o755);
    const plugin = tangi({ compiler, environments: { browser: "web", render: "backend" } });
    hook(plugin, "configResolved")({}, { root, createResolver: () => () => null, resolve: { conditions: [] } });
    const file = join(root, "entry.client.tg");
    const clientNode = { id: "client" };
    const serverNode = { id: "server" };
    const clientInvalidated: object[] = [];
    const serverInvalidated: object[] = [];
    const context = (name: string, consumer: string, node: object, invalidated: object[]) => ({
      environment: { name, config: { consumer }, moduleGraph: {
        getModulesByFile: (path: string) => path === file ? new Set([node]) : undefined,
        invalidateModule: (module: object) => invalidated.push(module),
      } },
      addWatchFile() {},
      resolve: (target: string) => target,
      error: ({ message }: { message: string }) => { throw new Error(message); },
    });
    const client = context("browser", "client", clientNode, clientInvalidated);
    const server = context("render", "server", serverNode, serverInvalidated);
    expect((await hook(plugin, "load")(client, file)).code).toBe("client:web");
    expect((await hook(plugin, "load")(server, file)).code).toBe("ssr:backend");
    expect(await hook(plugin, "resolveId")(client, "./dep.js", file, {})).toBe(join(root, "client.tg"));
    expect(await hook(plugin, "resolveId")(server, "./dep.js", file, {})).toBe(join(root, "ssr.tg"));
    expect(hook(plugin, "hotUpdate")(client, { file: join(root, "ssr.tg"), modules: [] })).toEqual([]);
    expect(hook(plugin, "hotUpdate")(server, { file: join(root, "ssr.tg"), modules: [] })).toEqual([serverNode]);
    expect(clientInvalidated).toEqual([]);
    await writeFile(failure, "");
    await expect(hook(plugin, "load")(server, file)).rejects.toThrow("Tangi compilation failed");
    expect(await hook(plugin, "resolveId")(server, "./dep.js", file, {})).toBeNull();
    expect(await hook(plugin, "resolveId")(client, "./dep.js", file, {})).toBe(join(root, "client.tg"));
    expect(hook(plugin, "hotUpdate")(client, { file: join(root, "unrelated.tg"), modules: [] })).toEqual([]);
    expect(hook(plugin, "hotUpdate")(server, { file: join(root, "unrelated.tg"), modules: [] })).toEqual([serverNode]);
    await rm(failure);
    await hook(plugin, "load")(server, file);
    expect(hook(plugin, "hotUpdate")(server, { file: join(root, "unrelated.tg"), modules: [] })).toEqual([]);
    // Older Vite supplies SSR through hook options instead of this.environment.
    const legacy = { ...client, environment: undefined };
    expect((await hook(plugin, "load")(legacy, file, { ssr: true })).code).toBe("ssr:inferred");
    expect((await hook(plugin, "load")(legacy, file, { ssr: false })).code).toBe("client:inferred");
    expect(await hook(plugin, "resolveId")(legacy, "./dep.js", file, { ssr: true })).toBe(join(root, "ssr.tg"));
    expect(await hook(plugin, "resolveId")(legacy, "./dep.js", file, { ssr: false })).toBe(join(root, "client.tg"));
    const graph = client.environment.moduleGraph;
    expect(hook(plugin, "handleHotUpdate")({}, { file: join(root, "client.tg"), modules: [], server: { moduleGraph: graph } })).toEqual([clientNode]);
    expect(hook(plugin, "handleHotUpdate")({}, { file: join(root, "client.tg"), modules: [], server: { environments: {}, moduleGraph: graph } })).toBeUndefined();
    expect(await hook(plugin, "load")(client, file + "?raw")).toBeNull();
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});

test("hot update separates an outstanding load from the new filesystem revision", async () => {
  const root = await mkdtemp(join(tmpdir(), "tangi-vite-inflight-"));
  const plugin = tangi({ root, compiler: join(root, "compiler") });
  let readyWatcher: FSWatcher | undefined;
  try {
    const file = join(root, "entry.tg");
    const release = join(root, "release");
    await writeFile(file, "old revision");
    await writeFile(join(root, "compiler"), `#!${process.execPath}
import { createInterface } from "node:readline";
import { watch } from "node:fs";
let first = true;
for await (const line of createInterface({input:process.stdin})) {
  const filename = JSON.parse(line);
  const code = await Bun.file(filename).text();
  if (first) {
    first = false;
    const released = new Promise(resolve => {
      const watcher = watch(${JSON.stringify(root)}, (_, name) => {
        if (name === "release") { watcher.close(); resolve(); }
      });
    });
    await Bun.write(${JSON.stringify(join(root, "ready"))}, "");
    await released;
  }
  console.log(JSON.stringify({result:{version:1,code,dependencies:[],resolutions:{}}}));
}
`);
    await chmod(join(root, "compiler"), 0o755);
    hook(plugin, "configResolved")({}, { root, createResolver: () => () => null, resolve: { conditions: [] } });
    const context = {
      environment: { name: "client", config: { consumer: "client" }, moduleGraph: {
        getModulesByFile: () => undefined, invalidateModule() {},
      } },
      addWatchFile() {},
      error: ({ message }: { message: string }) => { throw new Error(message); },
    };
    const ready = new Promise<void>(resolve => {
      readyWatcher = watch(root, (_, name) => {
        if (name === "ready") { readyWatcher?.close(); resolve(); }
      });
    });
    const old = hook(plugin, "load")(context, file);
    await ready;
    await writeFile(file, "new revision");
    hook(plugin, "hotUpdate")(context, { file, modules: [] });
    const current = hook(plugin, "load")(context, file);
    await writeFile(release, "");
    expect((await old).code).toBe("old revision");
    expect((await current).code).toBe("new revision");
  } finally {
    readyWatcher?.close();
    hook(plugin, "closeBundle")({});
    await rm(root, { recursive: true, force: true });
  }
});
