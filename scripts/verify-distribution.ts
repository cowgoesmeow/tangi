import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repo = resolve(import.meta.dir, "..");
const out = join(repo, "dist/linux-x64");
const version = JSON.parse(readFileSync(join(repo, "integrations/core/package.json"), "utf8")).version;
const sandbox = mkdtempSync(join(tmpdir(), "tangi distribution "));
const app = join(sandbox, "producer");
const consumer = join(sandbox, "consumer");
const bun = process.execPath;
const node = Bun.which("node")!;
const write = (dir: string, file: string, content: string) => writeFileSync(join(dir, file), content);
const json = (dir: string, file: string) => JSON.parse(readFileSync(join(dir, file), "utf8"));
function run(cwd: string, command: string, ...args: string[]) {
  // No Cargo, global Tangi, repository node_modules or inherited preload hooks.
  return execFileSync(command, args, { cwd, encoding: "utf8", timeout: 30_000,
    env: { HOME: sandbox, PATH: join(cwd, "node_modules/.bin") } }).trim();
}
function install(dir: string) {
  run(dir, bun, "install", "--ignore-scripts");
  run(dir, bun, "install", "--frozen-lockfile", "--ignore-scripts");
}

function mixedProducer(cli: string) {
  const dir = join(app, "mixed");
  mkdirSync(dir);
  for (let parent = dir; ; parent = resolve(parent, "..")) {
    assert(!existsSync(join(parent, "node_modules/.bin/tsrs")), "external tsrs in sandbox ancestry");
    if (parent === resolve(parent, "..")) break;
  }
  write(dir, "sdk.ts", `export type Box<T> = { value: T };
export function read<T>(box: Box<T>): T { return box.value; }
export function plusOne(n: number): number { return n + 1; }`);
  write(dir, "control.tg", 'import trusted { plusOne } from "./sdk"\nexport fn control(n: number): number { plusOne(n) }\n');
  run(dir, cli, "check", "control.tg");
  const source = `import trusted { Box, read, plusOne } from "./sdk"
export fn answer(box: Box<number>): number { plusOne(read(box)) }
`;
  write(dir, "main.tg", source);
  run(dir, cli, "check", "main.tg");
  run(dir, cli, "build", "main.tg", "--emit", "js", "--out-dir", "lib");
  write(dir, "consume.ts", `import { answer } from "./lib/main.js";
const result: number = answer({ value: 41 });
// @ts-expect-error a string payload must not satisfy Box<number>
answer({ value: "41" });
// @ts-expect-error result must not widen to any
const wrong: string = answer({ value: 41 });`);
  run(dir, node, join(repo, "node_modules/typescript/bin/tsc"), "--strict", "--noEmit", "--module", "nodenext", "consume.ts");
  for (const runtime of [node, bun]) {
    assert.equal(run(dir, runtime, "-e", 'import("./lib/main.js").then(({answer}) => console.log(answer({value:41})))'), "42");
  }
  write(dir, "main.tg", source.replace("Box<number>", "Box<string>"));
  const bad = spawnSync(cli, ["check", "main.tg"], { cwd: dir, encoding: "utf8", timeout: 30_000,
    env: { HOME: sandbox, PATH: join(dir, "node_modules/.bin") } });
  assert.equal(bad.status, 1, bad.stderr);
  const diagnostics = bad.stderr.replace(/\x1b\[[0-9;]*m/g, "");
  assert.match(diagnostics, /E001|TS2345/);
  assert.match(diagnostics, /main\.tg:2:/);
  assert.match(diagnostics, /plusOne/);
}

function configuredConsumers(cli: string) {
  const dir = join(app, "configured");
  mkdirSync(dir);
  write(dir, "tangi.jsonc", `{
    // Both targets must use their own declarations and linked export branch.
    "types": ["./extra.d.ts"],
    "environments": { "server": "node", "client": "browser", },
  }`);
  write(dir, "extra.d.ts", "type ReleaseNumber = number;");
  write(dir, "bridge.ts", "export function read(value: ReleaseNumber): number { return value; }");
  for (const target of ["server", "client"]) {
    write(dir, `entry.${target}.tg`, `import trusted { selected } from "@example/targets"
import trusted { read } from "./bridge"
export fn answer(): number { read(selected()) }
`);
    run(dir, cli, "check", `entry.${target}.tg`);
    run(dir, cli, "build", `entry.${target}.tg`, "--emit", "js", "--out-dir", `lib-${target}`);
    const map = json(dir, `lib-${target}/bridge.js.map`);
    assert.deepEqual(map.sources, ["../bridge.ts"]);
  }
  write(dir, "consume.ts", `import { answer as server } from "./lib-server/entry.server.js";
import { answer as client } from "./lib-client/entry.client.js";
const a: number = server();
const b: number = client();
// @ts-expect-error target declarations must retain their return types
const wrong: string = client();`);
  run(dir, node, join(repo, "node_modules/typescript/bin/tsc"), "--strict", "--noEmit", "--module", "nodenext", "consume.ts");
  write(dir, "bundle.mjs", `
    import { build } from "vite";
    import tangi from "@tangilang/vite-plugin";
    await build({root:".",configFile:false,logLevel:"error",plugins:[tangi()],
      ssr:{noExternal:["@example/targets"]},
      build:{ssr:"entry.server.tg",outDir:"ssr",rollupOptions:{output:{entryFileNames:"server.mjs"}}}});
    await build({root:".",configFile:false,logLevel:"error",plugins:[tangi()],
      build:{outDir:"client",lib:{entry:"entry.client.tg",formats:["es"],fileName:()=>"client.mjs"}}});
    // The SSR output does not exist until the preceding build finishes.
    console.log((await import("./ssr/server.mjs")).answer());
  `);
  assert.equal(run(dir, node, "bundle.mjs"), "42");
  assert(existsSync(join(dir, "client/client.mjs")));
  write(dir, "invalid.client.tg", 'import trusted { basename } from "node:path"\nexport fn name(): string { basename("example") }\n');
  const invalid = spawnSync(cli, ["check", "invalid.client.tg"], { cwd: dir, encoding: "utf8", timeout: 30_000,
    env: { HOME: sandbox, PATH: join(dir, "node_modules/.bin") } });
  assert.equal(invalid.status, 1, invalid.stderr);
  assert.match(invalid.stderr, /E_RUNTIME/);
}

try {
  execFileSync("sha256sum", ["--check", "SHA256SUMS"], { cwd: out, stdio: "inherit" });
  mkdirSync(join(app, "src"), { recursive: true });
  const local = (name: string) => "file:" + join(out, name + "-" + version + ".tgz");
  const scale = join(app, "packages/scale");
  mkdirSync(scale, { recursive: true });
  write(scale, "package.json", JSON.stringify({ name: "@example/scale", version: "1.0.0", type: "module",
    exports: { ".": { types: "./index.d.ts", import: "./index.js" } } }));
  write(scale, "index.d.ts", "export declare function twice(n: number): number;");
  write(scale, "index.js", "export function twice(n) { return n * 2; }");
  const scalePack = join(sandbox, "scale.tgz");
  const targets = join(app, "packages/targets");
  mkdirSync(targets, { recursive: true });
  write(targets, "package.json", JSON.stringify({ name: "@example/targets", version: "1.0.0", type: "module",
    exports: { ".": {
      browser: { types: "./browser.ts", import: "./browser.ts" },
      node: { types: "./server.ts", import: "./server.ts" },
    } } }));
  write(targets, "server.ts", "export function selected(): number { return Number(process.versions.node.length > 0) + 41; }");
  write(targets, "browser.ts", 'export function selected(): number { return document.title.length + 42; }');
  write(app, "package.json", JSON.stringify({ name: "producer", type: "module", private: true,
    workspaces: ["packages/*"], dependencies: { "@example/scale": "workspace:*", "@example/targets": "workspace:*" },
    devDependencies: { "@tangilang/cli": local("cli"), "@tangilang/core": local("core"), "@tangilang/bun-plugin": local("bun-plugin"),
      "@tangilang/vite-plugin": local("vite-plugin"), "@tangilang/esbuild-plugin": local("esbuild-plugin"),
      "@tangilang/rolldown-plugin": local("rolldown-plugin"), "@types/node": "^22",
      rolldown: "link:" + join(repo, "node_modules/rolldown"),
      // Only peer tools are linked. The Tangi packages themselves must install
      // from tarballs; reuse the repository lock for the entire peer graph.
      vite: "link:" + join(repo, "node_modules/vite"), esbuild: "link:" + join(repo, "node_modules/esbuild") },
    overrides: { "@tangilang/core": local("core") } }));
  install(app);
  const cli = join(app, "node_modules/.bin/tangi");
  assert.equal(run(app, "tangi", "--version"), "tangi " + version);
  assert.equal(run(app, bun, "x", "--no-install", "tangi", "--version"), "tangi " + version);
  assert.match(readFileSync(join(app, "node_modules/@tangilang/cli/THIRD-PARTY-NOTICES"), "utf8"), /tsrs_api v7\./);
  for (const name of ["cli", "core", "bun-plugin", "vite-plugin", "esbuild-plugin", "rolldown-plugin"]) {
    const path = "node_modules/@tangilang/" + name;
    const manifest = json(app, path + "/package.json");
    assert.equal(manifest.name, "@tangilang/" + name);
    assert.equal(manifest.version, version);
    assert.equal(manifest.private, true);
    assert(readFileSync(join(app, path, "LICENSE"), "utf8").includes("Permission is hereby granted"));
    if (name.endsWith("-plugin")) assert.equal(manifest.dependencies["@tangilang/core"], version);
  }
  mixedProducer(cli);
  write(app, "src/math.tg", "export fn inc(n: number): number { n + 1 }\n");
  write(app, "src/main.tg", 'import { inc } from "./math"\nexport fn answer(): number { inc(41) }\n');
  write(app, "load.ts", 'import tangi from "@tangilang/bun-plugin"; Bun.plugin(tangi()); console.log((await import("./src/main.tg")).answer());');
  assert.equal(run(app, bun, "load.ts"), "42");
  write(app, "bundle.mjs", `
    import { build as vite } from "vite";
    import { build as esbuild } from "esbuild";
    import vitePlugin from "@tangilang/vite-plugin";
    import { rolldown } from "rolldown";
    import rolldownPlugin from "@tangilang/rolldown-plugin";
    import esbuildPlugin from "@tangilang/esbuild-plugin";
    await vite({configFile:false, logLevel:"error", plugins:[vitePlugin()], build:{lib:{entry:"src/main.tg",formats:["es"],fileName:()=>"vite.mjs"}}});
    await esbuild({entryPoints:["src/main.tg"], bundle:true, plugins:[esbuildPlugin()], format:"esm", outfile:"dist/esbuild.mjs"});
    const bundle = await rolldown({ input:"src/main.tg", plugins:[rolldownPlugin()] });
    try { await bundle.write({ file:"dist/rolldown.mjs", format:"es", sourcemap:true }); }
    finally { await bundle.close(); }
    for (const file of ["vite", "esbuild", "rolldown"]) console.log((await import("./dist/"+file+".mjs")).answer());
  `);
  assert.equal(run(app, node, "bundle.mjs"), "42\n42\n42");
  for (const name of ["bun-plugin", "vite-plugin", "rolldown-plugin"]) {
    execFileSync(bun, ["run", "smoke.ts"], { cwd: join(repo, "integrations", name), stdio: "inherit",
      env: { ...process.env, TANGI_COMPILER: cli, PATH: join(app, "node_modules/.bin") + ":" + process.env.PATH }, timeout: 45_000 });
  }
  execFileSync(bun, ["scripts/verify-tools.ts"], { cwd: repo, stdio: "inherit",
    env: { ...process.env, TANGI: cli }, timeout: 90_000 });
  assert(!existsSync(join(app, ".tangi")), "imports must not publish files");
  run(scale, bun, "pm", "pack", "--filename", scalePack);
  configuredConsumers(cli);
  // Only the ancestor config defines this alias. Package resolution alone
  // must not be enough for the nested check to succeed.
  const nested = join(app, "tools/nested");
  mkdirSync(nested, { recursive: true });
  write(app, "tsconfig.json", JSON.stringify({ compilerOptions: { strict: true, module: "esnext",
    moduleResolution: "bundler", paths: { "#math": ["./src/math.tg"] } } }));
  write(nested, "entry.tg", 'import { inc } from "#math"\nimport trusted { twice } from "@example/scale"\nexport fn compute(n: number): number { twice(inc(n)) }\n');
  run(nested, cli, "check", "entry.tg");
  run(nested, cli, "build", "entry.tg", "--out-dir", "generated");
  assert(existsSync(join(nested, "generated/entry.ts")));
  write(app, "src/main.tg", 'import { inc } from "./math"\nimport trusted { twice } from "@example/scale"\nexport fn answer(): number { twice(inc(20)) }\n');
  run(app, cli, "check", "src");
  const build = () => run(app, cli, "build", "src", "--emit", "js", "--out-dir", "lib");
  build();
  const library = join(app, "lib");
  const manifest = json(library, ".tangi-manifest.json");
  for (const suffix of [".js", ".js.map", ".d.ts"]) assert(Object.hasOwn(manifest.files, "main" + suffix));
  assert(json(library, "main.js.map").mappings.length > 0);
  rmSync(library, { recursive: true });
  build();
  assert.deepEqual(json(library, ".tangi-manifest.json"), manifest);
  write(library, "package.json", JSON.stringify({ name: "built-math", version: "1.0.0", type: "module",
    dependencies: { "@example/scale": "1.0.0" }, files: ["*.js", "*.js.map", "*.d.ts"], exports: {
      ".": { types: "./main.d.ts", import: "./main.js" },
      "./math": { types: "./math.d.ts", import: "./math.js" },
    } }));
  const tarball = join(sandbox, "math.tgz");
  run(library, bun, "pm", "pack", "--filename", tarball);
  rmSync(app, { recursive: true });
  mkdirSync(consumer);
  write(consumer, "package.json", JSON.stringify({ type: "module", dependencies: { "built-math": "file:" + tarball },
    overrides: { "@example/scale": "file:" + scalePack } }));
  install(consumer);
  assert(!existsSync(join(consumer, "node_modules/@tangilang")));
  const installed = join(consumer, "node_modules/built-math");
  assert(!existsSync(join(installed, ".tangi-manifest.json")));
  for (const module of ["main", "math"]) {
    const map = json(installed, module + ".js.map");
    assert(map.mappings && map.sources.some((path: string) => path.endsWith(module + ".tg")));
    assert(!existsSync(join(installed, module + ".tg")));
  }
  const body = 'import { answer } from "built-math"; import { inc } from "built-math/math"; console.log(inc(answer()));';
  write(consumer, "main.mjs", body);
  write(consumer, "check.ts", body + '\nconst n: number = answer();\n// @ts-expect-error a number is not a string\nconst s: string = answer();');
  run(consumer, node, join(repo, "node_modules/typescript/bin/tsc"), "--strict", "--noEmit", "--module", "nodenext", "check.ts");
  for (const runtime of [node, bun]) assert.equal(run(consumer, runtime, "main.mjs"), "43");
  console.log("PASS: isolated CLI, legacy and configured plugins, linked SSR/client targets and compiler-free Node/Bun + strict TS consumers");
} finally {
  rmSync(sandbox, { recursive: true, force: true });
}
