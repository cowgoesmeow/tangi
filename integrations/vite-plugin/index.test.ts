import { expect, test } from "bun:test";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import floe from "./src/index";

// Exercise the plugin boundary without coupling to Vite's version-specific hook types.
function hook(plugin: object, name: string) {
  const value = (plugin as Record<string, unknown>)[name];
  if (typeof value !== "function") throw new Error(`Missing hook ${name}`);
  return (context: object, ...args: unknown[]) => Reflect.apply(value, context, args);
}

test("client and server compilation, resolutions, failures and HMR stay isolated", async () => {
  const root = await mkdtemp(join(tmpdir(), "floe-vite-environments-"));
  try {
    const compiler = join(root, "compiler");
    const failure = join(root, "fail-server");
    await writeFile(compiler, `#!${process.execPath}
const args = process.argv.slice(2);
const platform = args[args.indexOf('--platform') + 1];
const env = args.includes('--environment') ? args[args.indexOf('--environment') + 1] : 'inferred';
if (platform === 'ssr' && await Bun.file(${JSON.stringify(failure)}).exists()) process.exit(1);
console.log(JSON.stringify({version:1,code:platform + ':' + env,dependencies:[${JSON.stringify(root)} + '/' + platform + '.fl'],resolutions:{'./dep.js':${JSON.stringify(root)} + '/' + platform + '.fl'}}));
`);
    await chmod(compiler, 0o755);
    const plugin = floe({ compiler, environments: { browser: "web", render: "backend" } });
    hook(plugin, "configResolved")({}, { root, createResolver: () => () => null, resolve: { conditions: [] } });
    const file = join(root, "entry.client.fl");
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
    expect(await hook(plugin, "resolveId")(client, "./dep.js", file, {})).toBe(join(root, "client.fl"));
    expect(await hook(plugin, "resolveId")(server, "./dep.js", file, {})).toBe(join(root, "ssr.fl"));
    expect(hook(plugin, "hotUpdate")(client, { file: join(root, "ssr.fl"), modules: [] })).toEqual([]);
    expect(hook(plugin, "hotUpdate")(server, { file: join(root, "ssr.fl"), modules: [] })).toEqual([serverNode]);
    expect(clientInvalidated).toEqual([]);
    await writeFile(failure, "");
    await expect(hook(plugin, "load")(server, file)).rejects.toThrow("Floe compilation failed");
    expect(await hook(plugin, "resolveId")(server, "./dep.js", file, {})).toBeNull();
    expect(await hook(plugin, "resolveId")(client, "./dep.js", file, {})).toBe(join(root, "client.fl"));
    expect(hook(plugin, "hotUpdate")(client, { file: join(root, "unrelated.fl"), modules: [] })).toEqual([]);
    expect(hook(plugin, "hotUpdate")(server, { file: join(root, "unrelated.fl"), modules: [] })).toEqual([serverNode]);
    await rm(failure);
    await hook(plugin, "load")(server, file);
    expect(hook(plugin, "hotUpdate")(server, { file: join(root, "unrelated.fl"), modules: [] })).toEqual([]);
    // Older Vite supplies SSR through hook options instead of this.environment.
    const legacy = { ...client, environment: undefined };
    expect((await hook(plugin, "load")(legacy, file, { ssr: true })).code).toBe("ssr:inferred");
    expect((await hook(plugin, "load")(legacy, file, { ssr: false })).code).toBe("client:inferred");
    expect(await hook(plugin, "resolveId")(legacy, "./dep.js", file, { ssr: true })).toBe(join(root, "ssr.fl"));
    expect(await hook(plugin, "resolveId")(legacy, "./dep.js", file, { ssr: false })).toBe(join(root, "client.fl"));
    const graph = client.environment.moduleGraph;
    expect(hook(plugin, "handleHotUpdate")({}, { file: join(root, "client.fl"), modules: [], server: { moduleGraph: graph } })).toEqual([clientNode]);
    expect(hook(plugin, "handleHotUpdate")({}, { file: join(root, "client.fl"), modules: [], server: { environments: {}, moduleGraph: graph } })).toBeUndefined();
    expect(await hook(plugin, "load")(client, file + "?raw")).toBeNull();
  } finally {
    await rm(root, { recursive: true, force: true });
  }
});
