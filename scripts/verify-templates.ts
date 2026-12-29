// Opt-in: exercise the instructions from the generated files, outside the repo.
import assert from "node:assert/strict";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = mkdtempSync(join(tmpdir(), "tangi-templates-"));
function run(cwd: string, ...cmd: string[]) {
  const result = Bun.spawnSync(cmd, { cwd });
  assert.equal(result.exitCode, 0, [cwd, cmd.join(" "), result.stdout, result.stderr].join("\n"));
  return result.stdout.toString().trim();
}
function write(dir: string, file: string, text: string) {
  writeFileSync(join(dir, file), text);
}
function manifest(dir: string, fields: object) {
  mkdirSync(dir, { recursive: true });
  write(dir, "package.json", JSON.stringify({ type: "module", private: true, ...fields }));
}
function guide(dir: string) {
  return readFileSync(join(dir, "integration.md"), "utf8");
}
function blocks(dir: string, lang: string) {
  return guide(dir).split("```" + lang + "\n").slice(1).map(part => part.split("```")[0].trim());
}
function replay(dir: string) {
  const config = readFileSync(join(dir, "tangi.jsonc"), "utf8");
  assert.match(config, /\/\//);
  assert.match(config, /"runtime": "(node|es)"/);
  assert(!existsSync(join(dir, "tangi.json")));
  run(dir, "tangi", "fmt", "--check", "src");
  for (const command of blocks(dir, "sh")[0].split("\n")) {
    const output = run(dir, ...command.split(" "));
    if (command.includes("test")) assert.match(output, /Hello, Tangi!/);
  }
  const alias = "test/local.ts";
  write(dir, alias, 'import { greet, type Greeting } from "#tangi/index"; const result: Greeting = greet("Ada"); console.log(result.message);');
  assert.equal(run(dir, "bun", alias), "Hello, Ada!");
  assert.equal(run(dir, "node", "--experimental-strip-types", alias), "Hello, Ada!");
  const test = "test/consumer.ts";
  const valid = readFileSync(join(dir, test), "utf8");
  write(dir, test, valid.replace('greet("Tangi")', 'greet(42)'));
  const error = Bun.spawnSync(["bun", "x", "tsc", "--noEmit"], { cwd: dir });
  assert.notEqual(error.exitCode, 0);
  assert.match(error.stdout.toString(), /TS2345:.*number.*string/);
  write(dir, test, valid);
  run(dir, "bun", "x", "tsc", "--noEmit");
}

try {
  for (const name of ["my-project", "lib"]) {
    const dir = join(root, name);
    run(root, "tangi", "init", name, ...(name === "lib" ? ["--template", "library"] : []));
    run(dir, "bun", "install");
    replay(dir);
    if (name === "my-project") {
      assert.equal(run(dir, "bun", "run", "start"), "Hello, Tangi!");
      const deploy = join(root, "deploy");
      mkdirSync(deploy);
      for (const file of ["package.json", "main.mjs", "dist"]) {
        cpSync(join(dir, file), join(deploy, file), { recursive: true });
      }
      rmSync(dir, { recursive: true });
      for (const runtime of ["node", "bun"]) {
        const result = Bun.spawnSync([Bun.which(runtime)!, "main.mjs"], { cwd: deploy, env: { PATH: "" } });
        assert.equal(result.exitCode, 0, result.stderr.toString());
        assert.equal(result.stdout.toString().trim(), "Hello, Tangi!");
      }
      console.log("Verified standalone deployment on Node and Bun without source, dependencies or CLI");
    }
  }
  const lib = join(root, "lib");
  const consumer = join(root, "external");
  manifest(consumer, { dependencies: { "@local/lib": "file:../lib.tgz" }, devDependencies: { typescript: "6.0.3" } });
  const rootExports = JSON.parse(readFileSync(join(lib, "package.json"), "utf8")).exports["."];
  run(lib, "tangi", "config", "helpers");
  run(lib, "tangi", "build");
  assert.deepEqual(JSON.parse(readFileSync(join(lib, "package.json"), "utf8")).exports["."], rootExports);
  run(lib, "bun", "pm", "pack", "--filename", join(root, "lib.tgz"));
  write(consumer, "app.ts", blocks(lib, "ts")[0]);
  rmSync(lib, { recursive: true });
  run(consumer, "bun", "install");
  const installed = join(consumer, "node_modules/@local/lib");
  assert(existsSync(join(installed, "dist/index.js")));
  assert(existsSync(join(installed, "dist/index.d.ts")));
  assert(existsSync(join(installed, "dist/index.js.map")));
  assert(!existsSync(join(installed, "dist/.tangi-manifest.json")));
  assert(!existsSync(join(installed, "dist/src")));
  write(consumer, "helpers.ts", 'import { unwrapOr, isSome, matchResult } from "@local/lib/helpers"; import * as root from "@local/lib"; const n: number = unwrapOr(undefined as number | undefined, 42); if (n !== 42 || !isSome(0) || matchResult({ ok: true, value: 42 }, { Ok: n => n, Err: () => 0 }) !== 42 || "unwrapOr" in root) throw Error("helper contract"); console.log("helpers 42");');
  run(consumer, "bun", "x", "tsc", "--strict", "--module", "NodeNext", "--noEmit", "helpers.ts");
  for (const runtime of ["bun", "node"]) assert.equal(run(consumer, runtime, ...(runtime === "node" ? ["--experimental-strip-types"] : []), "helpers.ts"), "helpers 42");
  run(consumer, "bun", "x", "tsc", "--strict", "--module", "NodeNext", "--noEmit", "app.ts");
  for (const cmd of [["bun"], ["node", "--experimental-strip-types"]]) {
    assert.equal(run(consumer, ...cmd, "app.ts"), "Hello, Ada!");
  }

  const repo = join(root, "workspace");
  const domain = join(repo, "packages/domain");
  const sdk = join(repo, "packages/scale");
  const app = join(repo, "packages/app");
  const devDependencies = { typescript: "6.0.3" };
  manifest(repo, { workspaces: ["packages/*", "apps/*"] });
  const original = readFileSync(join(repo, "package.json"), "utf8");
  for (const [path, template] of [["packages/domain", "library"], ["apps/cli", "standalone"], ["apps/web", "react"], ["apps/site", "tanstack"]]) {
    run(repo, "tangi", "init", path, "--template", template, "--workspace");
    const dir = join(repo, path);
    const config = readFileSync(join(dir, "tangi.jsonc"), "utf8");
    assert.match(config, /\/\//);
    assert(!existsSync(join(dir, "tangi.json")));
    if (template === "tanstack") {
      assert.match(config, /"server": "node"/);
      assert.match(config, /"client": "browser"/);
    } else {
      const runtime = template === "library" ? "es" : template === "standalone" ? "node" : "browser";
      assert.match(config, new RegExp('"runtime": "' + runtime + '"'));
    }
    for (const file of ["node_modules", "bun.lock", "bun.lockb"]) {
      assert(!existsSync(join(dir, file)), path + "/" + file);
      assert(!existsSync(join(repo, file)), file);
    }
    assert.equal(readFileSync(join(repo, "package.json"), "utf8"), original);
    assert.match(guide(dir), /bun install` at the workspace root/);
  }
  manifest(sdk, { name: "@example/scale", version: "0.1.0", files: ["dist"], devDependencies, exports: { ".": { tangi: "./src/index.ts", types: "./dist/index.d.ts", import: "./dist/index.js" } } });
  mkdirSync(join(sdk, "src"));
  write(sdk, "src/index.ts", "export function twice(n: number): number { return n * 2; }");
  manifest(app, { name: "app", devDependencies, dependencies: { "@local/domain": "workspace:*", "@example/scale": "workspace:*" } });
  const api = readFileSync(join(domain, "src/index.tg"), "utf8");
  write(domain, "src/index.tg", api + `
export enum Status { Ready(number), Waiting, }
export fn currentStatus(): Status { Ready(42) }
`);
  run(repo, "bun", "install");
  mkdirSync(join(app, "src"));
  const samples = blocks(domain, "tangi");
  assert.equal(samples.length, 3);
  samples.forEach((source, i) => write(app, "src/sample" + i + ".tg", source + "\n"));
  write(app, "app.ts", blocks(domain, "ts")[0]);
  write(app, "src/abi.tg", `import { Status, currentStatus } from "@local/domain"
export fn count(): number {
    match currentStatus() {
        Ready(n) -> n,
        Waiting -> 0,
    }
}
`);
  run(app, "tangi", "fmt", "src");
  run(domain, "tangi", "fmt", "src");
  run(domain, "tangi", "check", "src");
  for (const dir of [sdk, domain]) assert(!existsSync(join(dir, "dist")));
  const nested = join(app, "src");
  run(nested, "tangi", "check", ".");
  run(app, "tangi", "add", "imports");
  const { imports } = JSON.parse(readFileSync(join(app, "package.json"), "utf8"));
  assert.equal(readFileSync(join(repo, "package.json"), "utf8"), original);
  run(app, "tangi", "build");
  for (const [producer, path, bad, importer] of [
    [domain, "src/index.tg", 'export fn greet(name: string): number { 0 }', "sample0.tg"],
    [sdk, "src/index.ts", 'export function twice(n: number): string { return String(n); }', "sample1.tg"],
  ]) {
    const good = readFileSync(join(producer, path), "utf8");
    write(producer, path, bad);
    const result = Bun.spawnSync(["tangi", "check", importer], { cwd: nested });
    assert.notEqual(result.exitCode, 0, path + " changed but importer passed");
    write(producer, path, good);
    run(nested, "tangi", "check", importer);
  }
  run(sdk, "bun", "x", "tsc", "--ignoreConfig", "--strict", "--module", "NodeNext", "--target", "ES2022", "--declaration", "--outDir", "dist", "src/index.ts");
  replay(domain);
  const cli = join(repo, "apps/cli");
  run(cli, "bun", "run", "test");
  assert.equal(run(cli, "bun", "run", "start"), "Hello, Tangi!");
  for (const name of ["web", "site"]) {
    const dir = join(repo, "apps", name);
    run(dir, "bun", "run", "tangi:check");
    run(dir, "bun", "run", "build");
    run(dir, "bun", "x", "tsc", name === "web" ? "-b" : "--noEmit");
  }
  run(app, "tangi", "check", "src");
  run(app, "tangi", "build");
  write(app, "local.mts", 'import { count } from "#tangi/abi"; const n: number = count(); console.log(n);');
  run(app, "bun", "x", "tsc", "--strict", "--module", "NodeNext", "--noEmit", "local.mts");
  run(app, "bun", "x", "tsc", "--strict", "--module", "NodeNext", "--noEmit", "app.ts");
  write(app, "consume.mjs", 'import { welcome } from "#tangi/sample0"; import { double } from "#tangi/sample1"; import { count } from "#tangi/abi"; console.log(welcome("Ada"), double(21), count());');
  for (const runtime of ["node", "bun"]) {
    assert.equal(run(app, runtime, "consume.mjs"), "Hello, Ada! 42 42");
    assert.equal(run(app, runtime, ...(runtime === "node" ? ["--experimental-strip-types"] : []), "app.ts"), "Hello, Ada!");
  }
  // Install distribution artifacts into a clean consumer without workspace links.
  for (const [dir, name] of [[domain, "domain"], [sdk, "scale"]]) {
    run(dir, "bun", "pm", "pack", "--filename", join(root, name + ".tgz"));
  }
  const packed = join(root, "packed");
  manifest(packed, { imports, dependencies: { "@local/domain": "file:../domain.tgz", "@example/scale": "file:../scale.tgz" } });
  cpSync(join(app, "dist"), join(packed, "dist"), { recursive: true });
  cpSync(join(app, "consume.mjs"), join(packed, "consume.mjs"));
  rmSync(repo, { recursive: true });
  run(packed, "bun", "install");
  for (const runtime of ["node", "bun"]) assert.equal(run(packed, runtime, "consume.mjs"), "Hello, Ada! 42 42");
  console.log("Verified unbuilt workspace sources, invalidation and source-free packages on Bun and Node");
} finally {
  rmSync(root, { recursive: true, force: true });
}
