import { mkdtempSync, cpSync, rmSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { spawnSync } from "node:child_process";
import assert from "node:assert/strict";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../..");
const cli = process.env.FLOE_BIN || join(repo, "target/ci/floe");
const tsc = join(repo, "node_modules/typescript/bin/tsc");
const root = mkdtempSync(join(tmpdir(), "floe-mixed-playground-"));
function run(command, args, success = true) {
  const result = spawnSync(command, args, { cwd: root, encoding: "utf8" });
  if (result.error) throw result.error;
  assert.equal(result.status === 0, success, result.stdout + result.stderr);
  return result.stdout + result.stderr;
}
const flags = ["--strict", "--noEmitOnError", "--target", "es2022", "--module", "commonjs", "--outDir", "dist"];
try {
  for (const dir of ["packages", "apps", "fixtures"]) cpSync(join(here, dir), join(root, dir), { recursive: true });
  run(cli, ["build", "packages/checkout/index.fl", "--out-dir", "."]);
  const emitted = readFileSync(join(root, "packages/checkout/index.ts"), "utf8");
  assert.ok(!emitted.includes("@ts-nocheck"));
  run(process.execPath, [tsc, ...flags, "apps/receipt/index.ts"]);
  const output = run(process.execPath, ["dist/apps/receipt/index.js"]);
  assert.deepEqual(JSON.parse(output), ["Total cents: 1200", "Total cents: 2250", "Total cents: 300", "Cannot checkout: Product unavailable", "Cannot checkout: Product unavailable", "Cannot checkout: Quantity must be positive"]);
  const rejectedTS = run(process.execPath, [tsc, ...flags, "--noEmit", "fixtures/rejected-consumer.ts"], false);
  assert.match(rejectedTS, /TS2345/);
  const rejectedFloe = run(cli, ["build", "fixtures/rejected-catalog.fl", "--out-dir", "."], false);
  assert.match(rejectedFloe, /string/);
  assert.match(rejectedFloe, /number/);
  assert.ok(!existsSync(join(root, "fixtures/rejected-catalog.ts")));
  cpSync(join(repo, "site/src/demos.ts"), join(root, "demos.ts"));
  run(process.execPath, [tsc, ...flags, "demos.ts"]);
  const { demos } = await import(pathToFileURL(join(root, "dist/demos.js")));
  const demo = demos.find(demo => demo.name === "checkout");
  assert.ok(demo, "migration demo must remain discoverable");
  writeFileSync(join(root, "browser-demo.fl"), demo.source);
  run(cli, ["build", "browser-demo.fl", "--out-dir", "."]);
  writeFileSync(join(root, "browser-driver.ts"), 'import { checkout } from "./browser-demo"; console.log(JSON.stringify(' + demo.call + '));');
  run(process.execPath, [tsc, ...flags, "browser-driver.ts"]);
  assert.equal(JSON.parse(run(process.execPath, ["dist/browser-driver.js"])), demo.result);
  console.log(output.trim());
  console.log("Mixed playground: real TS → Floe → TS runtime, strict consumer, both rejected boundaries and browser migration demo passed.");
} finally { rmSync(root, { recursive: true, force: true }); }
