// Local-only qualification; consumer sources and diagnostics never enter the repository.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repo = resolve(import.meta.dir, "../..");
const binary = resolve(Bun.which(process.env.FLOE ?? "floe") ?? process.env.FLOE ?? "floe");
const root = mkdtempSync(join(tmpdir(), "floe-migration-qualification-"));
const dependencies = join(repo, "node_modules");
const write = (name: string, text: string) => writeFileSync(join(root, name), text);
const run = (...args: string[]) => execFileSync(binary, args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
const tsc = (...args: string[]) => execFileSync("node", [join(dependencies, "typescript/bin/tsc"), "--ignoreConfig", "--strict", "--exactOptionalPropertyTypes", "--skipLibCheck", "--module", "NodeNext", "--target", "ES2022", ...args], { cwd: root, stdio: "pipe" });
console.log("Qualification directory:", root);
try {
  mkdirSync(join(root, "node_modules"));
  for (const name of ["typescript", "dequal", "@thi.ng/math", "@thi.ng/api"]) cpSync(join(dependencies, name), join(root, "node_modules", name), { recursive: true, dereference: true });
  write("package.json", '{"private":true,"type":"module"}');
  write("tsconfig.json", '{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"target":"ES2022","module":"NodeNext","skipLibCheck":true}}');
  // Published package subpath, not another constants-only conversion. Keep its runtime external.
  write("compare.ts", 'import { dequal as equal } from "dequal/lite";\nexport const same = equal;\n');
  run("api", "snapshot", "--entry", ".=compare.ts", "-o", "before.json");
  run("migrate", "compare.ts");
  run("api", "check", "before.json", "--entry", ".=compare.fl");
  run("api", "snapshot", "--entry", ".=compare.fl", "-o", "after.json");
  run("api", "check", "after.json", "--entry", ".=compare.ts");
  run("build", "compare.fl", "--emit", "js", "--out-dir", "generated");
  tsc("compare.ts", "--outDir", "original");
  write("consumer.ts", 'import { same } from "./generated/compare.js";\nconst result: boolean = same(["a"], ["a"]);\nexport { result };\n');
  tsc("consumer.ts", "--noEmit");
  write("parity.mjs", 'import assert from "node:assert/strict"; import {same as before} from "./original/compare.js"; import {same as after} from "./generated/compare.js"; for (const [a,b] of [[[],[]],[["a"],["a"]],[["a"],["b"]],[["a"],[]],[["a","b"],["b","a"]]]) { assert.equal(after(a,b),before(a,b)); }');
  execFileSync("node", ["parity.mjs"], { cwd: root, stdio: "inherit" });
  console.log("PASS dequal/lite: real migration, bidirectional public API, strict downstream consumer, Node parity");

  // Actual implementation migration, not an external imported function binding.
  cpSync(join(import.meta.dir, "polynomials.ts"), join(root, "polynomials.ts"));
  write("published.ts", 'export { smoothStep01, smootherStep01, expStep } from "@thi.ng/math/step";\n');
  run("api", "snapshot", "--entry", ".=published.ts", "-o", "polynomials-before.json");
  run("migrate", "polynomials.ts");
  run("api", "check", "polynomials-before.json", "--entry", ".=polynomials.fl");
  run("api", "snapshot", "--entry", ".=polynomials.fl", "-o", "polynomials-after.json");
  run("api", "check", "polynomials-after.json", "--entry", ".=published.ts");
  run("build", "polynomials.fl", "--emit", "js", "--out-dir", "polynomial-output");
  write("polynomial-consumer.ts", 'import {smoothStep01,smootherStep01,expStep} from "./polynomial-output/polynomials.js"; export const curves: number[] = [smoothStep01(0.5),smootherStep01(0.5),expStep(8,4,0.5)];');
  tsc("polynomial-consumer.ts", "--noEmit");
  write("polynomial-parity.mjs", 'import assert from "node:assert/strict"; import * as original from "@thi.ng/math/step"; import * as migrated from "./polynomial-output/polynomials.js"; const values = [-Infinity,-2,-1,-0,0,Number.MIN_VALUE,0.1,0.25,0.5,0.75,1,2,Infinity,NaN]; for(let i=0;i<=100;i++) values.push(i/100); let checks=0; for(const name of ["smoothStep01","smootherStep01"]) for(const x of values) { assert.ok(Object.is(migrated[name](x), original[name](x)), `${name}(${x})`); checks++; } for(const k of [0,0.005,0.5,8]) for(const n of [-10,0.25,4,20]) for(const x of values) { assert.ok(Object.is(migrated.expStep(k,n,x),original.expStep(k,n,x)), `expStep(${k},${n},${x})`); checks++; } console.log(`${checks} migrated polynomial runtime comparisons passed`);');
  execFileSync("node", ["polynomial-parity.mjs"], { cwd: root, stdio: "inherit" });
  console.log("PASS @thi.ng/math/step: migrated implementations, published bidirectional API and strict downstream");

  // Revisit the terminal-width boundary using the locked package's actual declarations.
  // Isolate safe option shapes rather than rename the public Result builtin collision.
  const types = readFileSync(join(dependencies, "fast-string-truncated-width/dist/types.d.ts"), "utf8");
  const options = types.slice(0, types.indexOf("type Result ="));
  assert.ok(options.includes("type WidthOptions ="));
  write("options.ts", options + "\nexport type { TruncationOptions, WidthOptions };\n");
  run("migrate", "options.ts");
  run("api", "snapshot", "--entry", ".=options.ts", "-o", "options-api.json");
  run("api", "check", "options-api.json", "--entry", ".=options.fl");
  run("api", "snapshot", "--entry", ".=options.fl", "-o", "options-after.json");
  run("api", "check", "options-after.json", "--entry", ".=options.ts");
  write("interface-list.ts", 'interface Data<T> { value: T; note?: string } export { type Data };');
  run("migrate", "interface-list.ts");
  run("api", "snapshot", "--entry", ".=interface-list.ts", "-o", "interface-list-before.json");
  run("api", "check", "interface-list-before.json", "--entry", ".=interface-list.fl");
  for (const [name, text] of [
    ["alias", 'type Data = { value: string }; export type { Data as Renamed };'],
    ["mixed", 'type Data = { value: string }; const value = 1; export { type Data, value };'],
    ["unknown", 'export type { Missing };'],
    ["mixed-unknown", 'type Data = { value: string }; export type { Data, Missing };'],
    ["value-as-type", 'const value = 1; export type { value };'],
    ["invalid-alias", 'type Data = { value: string }; export type { Missing as Data };'],
  ]) {
    write(`${name}.ts`, text);
    const result = spawnSync(binary, ["migrate", `${name}.ts`, "--dry-run"], { cwd: root, encoding: "utf8" });
    if (result.error) throw result.error;
    assert.equal(result.status, 1, `${name} exports must still fail closed`);
  }
  console.log("PASS terminal-width: extracted optional option records migrate without widening omission");

  // Only requested explicitly: copy selected real workload files; never execute in source.
  if (process.env.WAVELENGTH_SOURCE) {
    const source = resolve(process.env.WAVELENGTH_SOURCE);
    const consumer = join(root, "consumer-workload");
    mkdirSync(consumer);
    for (const name of ["shared.utils.ts", "format.utils.ts", "email.utils.ts"]) {
      cpSync(join(source, "packages/core/src/utilities", name), join(consumer, name));
    }
    symlinkSync(join(root, "node_modules"), join(consumer, "node_modules"));
    writeFileSync(join(consumer, "package.json"), '{"private":true,"type":"module"}');
    // Analysis is read-only and deliberately fails closed for this workload's unsupported forms.
    const analysis = spawnSync(binary, ["migrate", consumer, "--analyze"], { cwd: root, encoding: "utf8" });
    if (analysis.error) throw analysis.error;
    write("consumer-analysis.txt", analysis.stdout + analysis.stderr);
    assert.equal(analysis.status, 1, "unsupported real workload must not be declared ready");
    assert.match(analysis.stdout + analysis.stderr, /Unsupported|unsupported|manual|requires|Explicit/);
    // Exercise actual consumer behavior independently, without application services or secrets.
    tsc("consumer-workload/shared.utils.ts", "consumer-workload/format.utils.ts", "consumer-workload/email.utils.ts", "--outDir", "consumer-baseline");
    write("consumer-baseline/check.mjs", 'import assert from "node:assert/strict"; import {filterMap,toTitleCase,snakeToCamel} from "./shared.utils.js"; import {ensureHttpsUrl} from "./format.utils.js"; import {isRecipientQueryMarker,RECIPIENT_QUERY_MARKER} from "./email.utils.js"; assert.deepEqual(filterMap([1,2,3], x=>x>1,x=>x*2),[4,6]); assert.equal(toTitleCase("hELLO"),"Hello"); const obj={}; assert.equal(toTitleCase(obj),obj); assert.equal(snakeToCamel("one_two"),"oneTwo"); for (const x of [null,undefined,""]) assert.equal(ensureHttpsUrl(x),x); assert.equal(ensureHttpsUrl("example.org"),"https://example.org"); assert.equal(isRecipientQueryMarker([{chapter1:RECIPIENT_QUERY_MARKER,constituentId:1}]),true); assert.equal(isRecipientQueryMarker(null),false);');
    execFileSync("node", ["consumer-baseline/check.mjs"], { cwd: root, stdio: "inherit" });
    write("workload-interop.ts", 'import {filterMap} from "./consumer-workload/shared.utils.js"; import {smoothStep01,smootherStep01,expStep} from "./polynomial-output/polynomials.js"; export function curves(values: number[]): number[] { return filterMap(values, x => x >= 0 && x <= 1, x => smoothStep01(x) + smootherStep01(x) + expStep(8,4,x)); }');
    tsc("workload-interop.ts", "--outDir", "workload-output");
    // tsc emits copied workload code; use the actual deployed Floe JavaScript.
    cpSync(join(root, "polynomial-output"), join(root, "workload-output/polynomial-output"), { recursive: true });
    write("workload-output/parity.mjs", 'import assert from "node:assert/strict"; import {curves} from "./workload-interop.js"; import {filterMap} from "./consumer-workload/shared.utils.js"; import {smoothStep01,smootherStep01,expStep} from "@thi.ng/math/step"; const values=[-1,0,0.1,0.5,0.9,1,2,NaN]; assert.deepEqual(curves(values),filterMap(values,x=>x>=0&&x<=1,x=>smoothStep01(x)+smootherStep01(x)+expStep(8,4,x))); console.log("Copied workload consumes emitted Floe implementations with strict typing and runtime parity");');
    execFileSync("node", ["workload-output/parity.mjs"], { cwd: root, stdio: "inherit" });
    console.log("PASS disposable consumer workload: baseline runtime and fail-closed migration analysis (private diagnostics retained only in temp)");
  }
  if (process.env.FLOE_MIGRATION_KEEP !== "1") rmSync(root, { recursive: true, force: true });
} catch (error) {
  console.error("Qualification failed; fixture retained:", root);
  throw error;
}
