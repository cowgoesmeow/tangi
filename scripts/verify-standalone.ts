import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { version } from "../integrations/core/package.json";

const packs = resolve(import.meta.dir, "../dist/linux-x64");
const root = mkdtempSync(join(tmpdir(), "tangi standalone "));
const app = join(root, "shipping");
const local = (name: string) => "file:" + join(packs, name + "-" + version + ".tgz");
const bun = process.execPath;
const node = Bun.which("node")!;
const cli = join(app, "node_modules/.bin/tangi");
const options = (cwd: string) => ({ cwd, timeout: 15000, encoding: "utf8" as const,
  env: { HOME: root, PATH: join(cwd, "node_modules/.bin") } });
const run = (cwd: string, cmd: string, ...args: string[]) => execFileSync(cmd, args, options(cwd)).trim();
const write = (file: string, data: string) => writeFileSync(join(app, file), data);
const source = (fee: string) => `import { money } from "./currency"

export fn shipping(items: number): string {
    money(items * ${fee})
}
`;
function build(release: string, fee: string) {
  write("shipping.tg", source(fee));
  run(app, cli, "fmt", "--check", "shipping.tg");
  run(app, cli, "check", "shipping.tg");
  run(app, cli, "build", "shipping.tg", "--emit", "js", "--dependencies", "emit", "--out-dir", release);
  renameSync(join(app, release), join(root, release));
}
function deploy(release: string, expected: string) {
  symlinkSync(release, join(root, "next"));
  renameSync(join(root, "next"), join(root, "live"));
  for (const runtime of [node, bun]) {
    const result = run(root, runtime, "server.mjs");
    assert.deepEqual(JSON.parse(result), [200, expected, 400]);
  }
}
try {
  mkdirSync(app);
  write("package.json", JSON.stringify({ private: true, type: "module", devDependencies: {
    "@tangilang/cli": local("cli"), "@tangilang/core": local("core"), "@tangilang/bun-plugin": local("bun-plugin"),
    "@types/bun": "^1.3.0",
  }, overrides: { "@tangilang/core": local("core") } }));
  run(app, bun, "install", "--ignore-scripts");
  run(app, bun, "install", "--ignore-scripts", "--frozen-lockfile");
  assert.equal(run(app, cli, "--version"), "tangi " + version);
  write("currency.ts", 'export function money(cents: number): string { return "$" + (cents / 100).toFixed(2); }');
  write("dev.ts", 'import tangi from "@tangilang/bun-plugin"; Bun.plugin(tangi()); console.log((await import("./shipping.tg")).shipping(2));');
  writeFileSync(join(root, "package.json"), '{"type":"module"}');
  writeFileSync(join(root, "server.mjs"), `import { createServer } from "node:http";
import { once } from "node:events";
import { shipping } from "./live/shipping.js";
const server = createServer((req, res) => {
  const items = Number(new URL(req.url, "http://localhost").searchParams.get("items"));
  if (!Number.isSafeInteger(items) || items < 1 || items > 1000) {
    res.writeHead(400).end();
    return;
  }
  res.end(shipping(items));
});
server.listen(0, "127.0.0.1");
await once(server, "listening");
try {
  const url = "http://127.0.0.1:" + server.address().port + "/quote?items=";
  const ok = await fetch(url + "2");
  const bad = await fetch(url + "-1");
  console.log(JSON.stringify([ok.status, await ok.text(), bad.status]));
} finally { server.close(); }
`);
  build("v1", "125");
  assert.equal(run(app, bun, "dev.ts"), "$2.50");
  deploy("v1", "$2.50");
  write("shipping.tg", source('"bad"'));
  const failed = spawnSync(cli, ["build", "shipping.tg", "--emit", "js", "--dependencies", "emit", "--out-dir", "broken"], options(app));
  assert.equal(failed.status, 1, failed.stderr);
  assert.match(failed.stderr, /shipping\.tg:4:/);
  assert(!existsSync(join(app, "broken/shipping.js")));
  write("tangi.jsonc", `{
    // The second release opts into Bun; the first remains a legacy build.
    "runtime": "bun",
    "types": ["./shipping.d.ts"],
  }`);
  write("shipping.d.ts", "type ShippingCents = number;");
  write("currency.ts", 'export function money(cents: ShippingCents): string { return "$" + (cents / 100).toFixed(2); }');
  write("bun-runtime.ts", "export function runtime(): string { return Bun.version; }");
  write("runtime.tg", 'import { runtime } from "./bun-runtime"\nexport fn version(): string { runtime() }\n');
  run(app, cli, "check", "runtime.tg");
  // Dynamic loading exercises the plugin registration boundary.
  write("configured.ts", 'import tangi from "@tangilang/bun-plugin"; Bun.plugin(tangi()); console.log((await import("./runtime.tg")).version());');
  assert.equal(run(app, bun, "configured.ts"), Bun.version);
  build("v2", "175");
  assert.equal(run(app, bun, "dev.ts"), "$3.50");
  rmSync(app, { recursive: true });
  deploy("v2", "$3.50");
  deploy("v1", "$2.50");
  console.log("PASS: legacy and configured standalone Bun plugin, rejected edit, Node/Bun HTTP deployment, upgrade and rollback");
} finally {
  rmSync(root, { recursive: true, force: true });
}
