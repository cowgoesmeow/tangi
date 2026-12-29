import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const dependencies = join(import.meta.dir, "node_modules");
const binary = resolve(Bun.which(process.env.TANGI ?? "tangi") ?? process.env.TANGI ?? "tangi");
const root = mkdtempSync(join(tmpdir(), "tangi-date-fns-"));
const run = (command: string, ...args: string[]) => execFileSync(command, args, { cwd: root, stdio: "inherit" });
console.log("date-fns/constants migration fixture:", root);
symlinkSync(dependencies, join(root, "node_modules"));
writeFileSync(join(root, "package.json"), '{"type":"module","private":true}');
writeFileSync(join(root, "tsconfig.json"), JSON.stringify({ compilerOptions: {
  strict: true, exactOptionalPropertyTypes: true, target: "ES2022", module: "NodeNext", types: [],
} }));
const original = readFileSync(join(import.meta.dir, "upstream/constants.ts"), "utf8");
copyFileSync(join(import.meta.dir, "upstream/constants.ts"), join(root, "constants.ts"));
run(binary, "migrate", "constants.ts", "--dry-run");
run(binary, "migrate", "constants.ts");
if (readFileSync(join(root, "constants.ts"), "utf8") !== original) throw Error("Original source changed");
run(binary, "build", "constants.tg", "--emit", "js", "--out-dir", "lib");
// Compare the real published declaration surface, not a handwritten approximation.
for (const [from, to] of [
  ["node_modules/date-fns/constants.d.ts", "lib/constants.d.ts"],
  ["lib/constants.d.ts", "node_modules/date-fns/constants.d.ts"],
]) {
  run(binary, "api", "snapshot", "--output", "api.json", "--entry", `.=${from}`);
  run(binary, "api", "check", "api.json", "--entry", `.=${to}`);
}
writeFileSync(join(root, "consumer.ts"), `
import * as original from "date-fns/constants";
import * as candidate from "./lib/constants.js";
const acceptsOriginal: typeof original = candidate;
const acceptsCandidate: typeof candidate = original;
export const limit: number = acceptsOriginal.maxTime + acceptsCandidate.minTime;
`);
run("node", join(dependencies, "typescript/bin/tsc"), "--strict", "--exactOptionalPropertyTypes", "--target", "ES2022", "--module", "NodeNext", "consumer.ts");
writeFileSync(join(root, "runtime.mjs"), `
import assert from "node:assert/strict";
const saved = Math.pow;
try {
  const observations = [];
  for (const specifier of ["date-fns/constants", "./lib/constants.js"]) {
    const calls = [];
    Math.pow = (...args) => { calls.push(args); return saved(...args); };
    // Test boundary: import only after installing the Math.pow observation hook.
    const api = await import(specifier);
    observations.push({ keys: Object.keys(api), values: Object.values(api), calls });
    assert.equal(api.maxTime, 8640000000000000);
    assert.equal(api.minTime, -8640000000000000);
    assert.equal(api.secondsInQuarter, api.secondsInYear / 4);
  }
  assert.deepEqual(observations[0].calls, [[10, 8]]);
  assert.deepEqual(observations[1], observations[0]);
} finally { Math.pow = saved; }
console.log("PASS: original date-fns/constants API, every runtime export, and initializer call order");
`);
run("node", "runtime.mjs");
if (process.env.TANGI_MIGRATION_KEEP !== "1") rmSync(root, { recursive: true, force: true });
