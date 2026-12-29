import { mkdtempSync, cpSync, rmSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { spawnSync } from "node:child_process";
import assert from "node:assert/strict";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../..");
const cli = process.env.TANGI_BIN || join(repo, "target/ci/tangi");
const tsc = join(repo, "node_modules/typescript/bin/tsc");
const root = mkdtempSync(join(tmpdir(), "tangi-mixed-playground-"));
function run(command, args, success = true) {
  const result = spawnSync(command, args, { cwd: root, encoding: "utf8" });
  if (result.error) throw result.error;
  assert.equal(result.status === 0, success, result.stdout + result.stderr);
  return result.stdout + result.stderr;
}
const flags = ["--strict", "--noEmitOnError", "--target", "es2022", "--module", "commonjs", "--outDir", "dist"];
try {
  for (const dir of ["packages", "apps", "fixtures"]) cpSync(join(here, dir), join(root, dir), { recursive: true });
  run(cli, ["build", "packages/checkout/index.tg", "--out-dir", "."]);
  const emitted = readFileSync(join(root, "packages/checkout/index.ts"), "utf8");
  assert.ok(!emitted.includes("@ts-nocheck"));
  run(process.execPath, [tsc, ...flags, "apps/receipt/index.ts"]);
  const output = run(process.execPath, ["dist/apps/receipt/index.js"]);
  assert.deepEqual(JSON.parse(output), ["Total cents: 1200", "Total cents: 2250", "Total cents: 300", "Cannot checkout: Product unavailable", "Cannot checkout: Product unavailable", "Cannot checkout: Quantity must be positive",
    "Discount cents: 50", "Discount cents: 0", "Unknown coupon", "Bundle 2", "Not stocked"]);
  const rejectedTS = run(process.execPath, [tsc, ...flags, "--noEmit", "fixtures/rejected-consumer.ts"], false);
  assert.match(rejectedTS, /TS2345/);
  const rejectedTangi = run(cli, ["build", "fixtures/rejected-catalog.tg", "--out-dir", "."], false);
  assert.match(rejectedTangi, /string/);
  assert.match(rejectedTangi, /number/);
  assert.ok(!existsSync(join(root, "fixtures/rejected-catalog.ts")));
  cpSync(join(repo, "site/src/demos.ts"), join(root, "demos.ts"));
  run(process.execPath, [tsc, ...flags, "demos.ts"]);
  const { demos } = await import(pathToFileURL(join(root, "dist/demos.js")));
  for (const name of ["checkout", "findBundle"]) {
    const demo = demos.find(demo => demo.name === name);
    assert.ok(demo, name);
    writeFileSync(join(root, name + ".tg"), demo.source);
    run(cli, ["build", name + ".tg", "--out-dir", "."]);
    writeFileSync(join(root, name + "-driver.ts"),
      'import { ' + name + ' } from "./' + name + '"; console.log(JSON.stringify(' + demo.call + '));');
    writeFileSync(join(root, name + "-original.ts"), demo.typescript + '\nconsole.log(JSON.stringify(' + demo.call + '));');
    run(process.execPath, [tsc, ...flags, name + "-driver.ts", name + "-original.ts"]);
    for (const suffix of ["-driver", "-original"]) {
      assert.equal(JSON.parse(run(process.execPath, ["dist/" + name + suffix + ".js"])), demo.result);
    }
  }
  console.log(output.trim());
  console.log("Mixed playground: real TS → Tangi → TS runtime, strict consumer, both rejected boundaries and browser migration demo passed.");
} finally { rmSync(root, { recursive: true, force: true }); }
