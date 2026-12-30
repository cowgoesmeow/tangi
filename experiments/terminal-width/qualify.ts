// Local-only qualification; consumer sources and diagnostics never enter the repository.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repo = resolve(import.meta.dir, "../..");
const binary = resolve(Bun.which(process.env.TANGI ?? "tangi") ?? process.env.TANGI ?? "tangi");
const root = mkdtempSync(join(tmpdir(), "tangi-migration-qualification-"));
const dependencies = join(repo, "node_modules");
const write = (name: string, text: string) => writeFileSync(join(root, name), text);
const run = (...args: string[]) => execFileSync(binary, args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
const tscArgs = [join(dependencies, "typescript/bin/tsc"), "--ignoreConfig", "--strict", "--exactOptionalPropertyTypes", "--skipLibCheck", "--module", "NodeNext", "--target", "ES2022"];
const tsc = (...args: string[]) => execFileSync("node", [...tscArgs, ...args], { cwd: root, stdio: "pipe" });
function privateCommand(log: string, command: string, args: string[], expectedStatus = 0): string {
  const result = spawnSync(command, args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  const output = (result.stdout ?? "") + (result.stderr ?? "");
  write(log, output + (result.error ? `\n${result.error.stack}` : ""));
  if (result.error || result.signal || result.status !== expectedStatus) {
    // Never attach the subprocess error as cause: it can contain source excerpts.
    throw new Error(`Private check failed; details retained in fixture log ${log}`);
  }
  return output;
}
console.log("Qualification directory:", root);
try {
  mkdirSync(join(root, "node_modules"));
  for (const name of ["typescript", "dequal", "@thi.ng/math", "@thi.ng/api"]) cpSync(join(dependencies, name), join(root, "node_modules", name), { recursive: true, dereference: true });
  write("package.json", '{"private":true,"type":"module"}');
  write("tsconfig.json", '{"compilerOptions":{"strict":true,"exactOptionalPropertyTypes":true,"target":"ES2022","module":"NodeNext","skipLibCheck":true}}');
  // Synthetic failures exercise the same private tsc/Node paths without private data.
  write("privacy-sentinel.ts", 'export const value: never = 1;');
  for (const [log, args] of [
    ["privacy-types.log", [...tscArgs, "privacy-sentinel.ts", "--noEmit"]],
    ["privacy-node.log", ["-e", 'throw new Error("privacy-sentinel")']],
  ] as const) {
    let caught: unknown;
    try { privateCommand(log, "node", [...args]); } catch (error) { caught = error; }
    assert.ok(caught instanceof Error, "privacy regression must exercise failure");
    assert.equal(caught.message.includes("privacy-sentinel"), false, "private output escaped into failure summary");
    assert.equal("cause" in caught || "stdout" in caught || "stderr" in caught, false, "private error payload escaped");
    assert.equal(readFileSync(join(root, log), "utf8").includes("privacy-sentinel"), true, "private failure details were not retained");
  }
  // Published package subpath, not another constants-only conversion. Keep its runtime external.
  write("compare.ts", 'import { dequal as equal } from "dequal/lite";\nexport const same = equal;\n');
  run("api", "snapshot", "--entry", ".=compare.ts", "-o", "before.json");
  run("migrate", "compare.ts");
  run("api", "check", "before.json", "--entry", ".=compare.tg");
  run("api", "snapshot", "--entry", ".=compare.tg", "-o", "after.json");
  run("api", "check", "after.json", "--entry", ".=compare.ts");
  run("build", "compare.tg", "--emit", "js", "--out-dir", "generated");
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
  run("api", "check", "polynomials-before.json", "--entry", ".=polynomials.tg");
  run("api", "snapshot", "--entry", ".=polynomials.tg", "-o", "polynomials-after.json");
  run("api", "check", "polynomials-after.json", "--entry", ".=published.ts");
  run("build", "polynomials.tg", "--emit", "js", "--out-dir", "polynomial-output");
  // Only the installed package changes. Fresh processes cannot reuse a module
  // cache, and each replacement removes every file from the previous build.
  tsc("polynomials.ts", "--declaration", "--outDir", "polynomial-original");
  write("polynomial-consumer.ts", `import { smoothStep01, smootherStep01, expStep } from "curves";
const values: number[] = [smoothStep01(0.5), smootherStep01(0.5), expStep(8, 4, 0.5)];
if (false) {
  // @ts-expect-error exported inputs must stay numeric
  smoothStep01("0.5");
  // @ts-expect-error a widened any return would hide this error
  const text: string = expStep(8, 4, 0.5);
}
console.log(JSON.stringify(values));`);
  const installed = join(root, "node_modules/curves");
  for (const build of ["polynomial-original", "polynomial-output", "polynomial-original"]) {
    rmSync(installed, { recursive: true, force: true });
    cpSync(join(root, build), installed, { recursive: true });
    write("node_modules/curves/package.json", JSON.stringify({
      name: "curves", type: "module",
      exports: { ".": { types: "./polynomials.d.ts", import: "./polynomials.js" } },
    }));
    run("api", "check", "polynomials-before.json", "--entry", ".=node_modules/curves/polynomials.d.ts");
    tsc("polynomial-consumer.ts", "--noUncheckedIndexedAccess");
    for (const runtime of ["node", "bun"]) {
      const output = execFileSync(runtime, ["polynomial-consumer.js"], { cwd: root, encoding: "utf8" });
      assert.deepEqual(JSON.parse(output), [0.5, 0.5, 1 - Math.exp(-0.5)], `${runtime}: ${build}`);
    }
  }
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
  run("api", "check", "options-api.json", "--entry", ".=options.tg");
  run("api", "snapshot", "--entry", ".=options.tg", "-o", "options-after.json");
  run("api", "check", "options-after.json", "--entry", ".=options.ts");
  write("interface-list.ts", 'interface Data<T> { value: T; note?: string } export { type Data };');
  run("migrate", "interface-list.ts");
  run("api", "snapshot", "--entry", ".=interface-list.ts", "-o", "interface-list-before.json");
  run("api", "check", "interface-list-before.json", "--entry", ".=interface-list.tg");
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
    // Keep the overloaded TypeScript facade. Compile the migrated rules from
    // source rather than relying on a previously generated workspace artifact.
    const rules = join(source, "packages/core/src/tangi");
    const migrated = existsSync(join(rules, "format.tg"));
    const months = existsSync(join(rules, "month.tg"));
    const experience = existsSync(join(rules, "experience.tg"));
    const names = existsSync(join(rules, "name.tg"));
    if (migrated || months || experience || names) {
      mkdirSync(join(root, "rules"));
      if (migrated) cpSync(join(rules, "format.tg"), join(root, "rules/format.tg"));
      if (months) {
        cpSync(join(rules, "month.tg"), join(root, "rules/month.tg"));
        cpSync(join(source, "packages/core/src/utilities/month.utils.ts"), join(consumer, "month.utils.ts"));
      }
      if (experience) cpSync(join(rules, "experience.tg"), join(root, "rules/experience.tg"));
      if (names) cpSync(join(rules, "name.tg"), join(root, "rules/name.tg"));
      privateCommand("consumer-build.log", binary, ["build", "rules", "--emit", "js", "--out-dir", "generated"]);
    }
    // Analysis is read-only and deliberately fails closed for this workload's unsupported forms.
    const analysis = privateCommand("consumer-analysis.txt", binary, ["migrate", consumer, "--analyze"], 1);
    const diagnostics = analysis.replaceAll("\\", "/").split("\n");
    for (const [file, reason] of [
      ["email.utils.ts", "Nullable conversion would erase distinct null/undefined states"],
      ["format.utils.ts", "[migration/overload-or-ambient-function]"],
      ["shared.utils.ts", "[migration/overload-or-ambient-function]"],
    ]) {
      const refusal = diagnostics.find(line => line.includes(`/consumer-workload/${file}: NOT READY `));
      if (!refusal?.includes(reason)) {
        throw new Error(`Private migration refusal reason changed for ${file}; inspect consumer-analysis.txt in the retained fixture`);
      }
    }
    // Exercise actual consumer behavior independently, without application services or secrets.
    const facades = ["shared", "format", "email"];
    if (months) facades.push("month");
    privateCommand("consumer-baseline-types.log", "node", [...tscArgs, ...facades.map(name => `consumer-workload/${name}.utils.ts`), "--outDir", "consumer-baseline"]);
    if (names) {
      write("names.mts", `
        function equal(actual: string, expected: string) {
          if (actual !== expected) throw new Error(JSON.stringify({ actual, expected }));
        }
        import { fullName, withClassYear } from "./generated/name.js";
        equal(fullName(undefined, undefined), " ");
        // Wavelength normalizes nullable domain inputs before crossing the Option boundary.
        const display = (last: string | null) => fullName("Ada", last ?? undefined);
        equal(display(null), "Ada ");
        const name = fullName("Ada", "Lovelace");
        equal(withClassYear(name, "2026"), "Ada Lovelace '26");
        equal(withClassYear(name, "20.5"), "Ada Lovelace '.5");
        for (const year of [null, undefined, "", "99", "10000"]) equal(withClassYear(name, year ?? undefined), name);
      `);
      privateCommand("name-types.log", "node", [...tscArgs, "names.mts"]);
      privateCommand("name-runtime.log", "node", ["names.mjs"]);
      console.log("PASS display names, missing values and class year formatting");
    }
    if (experience) {
      cpSync(join(source, "packages/core/src/domain/experiences.ts"), join(root, "domain/experiences.ts"));
      cpSync(join(source, "packages/core/src/utilities/month.utils.ts"), join(root, "utilities/month.utils.ts"));
      privateCommand("experience-types.log", "node", [...tscArgs, "domain/experiences.ts"]);
      write("order.mjs", `
        import assert from "node:assert/strict";
        import { sortPositions, sortConstituentPositions, sortExperiences } from "./domain/experiences.js";
        const row = { isCurrent: false, startYear: 2019, endYear: 2023, startMonth: null, endMonth: 4 };
        const ongoing = { ...row, endYear: null };
        const missing = { ...ongoing, startYear: null, isCurrent: true };
        for (const sort of [sortPositions, sortConstituentPositions, sortExperiences]) {
          const input = [missing, row, ongoing];
          assert.equal(sort(input), input);
          assert.deepEqual(input, sort === sortExperiences ? [row, ongoing, missing] : [ongoing, row, missing]);
        }
      `);
      privateCommand("experience-runtime.log", "node", ["order.mjs"]);
      console.log("PASS experience sorting, strict facade and missing-year policies");
    }
    if (months) {
      write("consumer-baseline/month.mjs", `
        import assert from "node:assert/strict";
        import { MonthValues, monthNameToVal, monthNumToName, fixMonthForEs } from "./month.utils.js";
        for (const [i, name] of MonthValues.entries()) {
          assert.equal(monthNameToVal(name), i + 1);
          assert.equal(monthNumToName(String(i + 1).padStart(2, '0')), name);
        }
        for (const input of [null, undefined, "1e1", 0, 1.5, 13]) assert.equal(monthNumToName(input), null);
        for (const input of [null, undefined, 0, 13]) assert.equal(fixMonthForEs(input), input);
      `);
      privateCommand("consumer-month.log", "node", ["consumer-baseline/month.mjs"]);
      console.log("PASS migrated month rules, strict facade, round trips and missing values");
    }
    if (migrated) {
      write("consumer-baseline/format.mjs", `
        import assert from "node:assert/strict";
        import { ensureHttpsUrl, formatDateTimeStamp } from "./format.utils.js";
        for (const value of [null, undefined, "", "http-local", "https://example.org"]) {
          assert.equal(ensureHttpsUrl(value), value);
        }
        assert.equal(ensureHttpsUrl("EXAMPLE.ORG"), "https://EXAMPLE.ORG");
        for (const ms of [-1001, -1, 0, 999, 1000, NaN]) {
          assert.equal(formatDateTimeStamp(new Date(ms)), Math.floor(ms / 1000));
        }
        for (const value of [null, undefined]) assert.equal(formatDateTimeStamp(value), value);
      `);
      privateCommand("consumer-format.log", "node", ["consumer-baseline/format.mjs"]);
      console.log("PASS migrated formatting rules with strict TypeScript facade and Node runtime");
    }
    write("consumer-baseline/check.mjs", 'import assert from "node:assert/strict"; import {filterMap,toTitleCase,snakeToCamel} from "./shared.utils.js"; import {ensureHttpsUrl} from "./format.utils.js"; import {isRecipientQueryMarker,RECIPIENT_QUERY_MARKER} from "./email.utils.js"; assert.deepEqual(filterMap([1,2,3], x=>x>1,x=>x*2),[4,6]); assert.equal(toTitleCase("hELLO"),"Hello"); const obj={}; assert.equal(toTitleCase(obj),obj); assert.equal(snakeToCamel("one_two"),"oneTwo"); for (const x of [null,undefined,""]) assert.equal(ensureHttpsUrl(x),x); assert.equal(ensureHttpsUrl("example.org"),"https://example.org"); assert.equal(isRecipientQueryMarker([{chapter1:RECIPIENT_QUERY_MARKER,constituentId:1}]),true); assert.equal(isRecipientQueryMarker(null),false);');
    privateCommand("consumer-baseline-runtime.log", "node", ["consumer-baseline/check.mjs"]);
    write("workload-interop.ts", 'import {filterMap} from "./consumer-workload/shared.utils.js"; import {smoothStep01,smootherStep01,expStep} from "./polynomial-output/polynomials.js"; export function curves(values: number[]): number[] { return filterMap(values, x => x >= 0 && x <= 1, x => smoothStep01(x) + smootherStep01(x) + expStep(8,4,x)); }');
    privateCommand("consumer-interop-types.log", "node", [...tscArgs, "workload-interop.ts", "--outDir", "workload-output"]);
    // tsc emits copied workload code; use the actual deployed Tangi JavaScript.
    cpSync(join(root, "polynomial-output"), join(root, "workload-output/polynomial-output"), { recursive: true });
    write("workload-output/parity.mjs", 'import assert from "node:assert/strict"; import {curves} from "./workload-interop.js"; import {filterMap} from "./consumer-workload/shared.utils.js"; import {smoothStep01,smootherStep01,expStep} from "@thi.ng/math/step"; const values=[-1,0,0.1,0.5,0.9,1,2,NaN]; assert.deepEqual(curves(values),filterMap(values,x=>x>=0&&x<=1,x=>smoothStep01(x)+smootherStep01(x)+expStep(8,4,x))); console.log("Copied workload consumes emitted Tangi implementations with strict typing and runtime parity");');
    privateCommand("consumer-interop-runtime.log", "node", ["workload-output/parity.mjs"]);
    console.log("PASS disposable consumer workload: baseline runtime and fail-closed migration analysis (private diagnostics retained only in temp)");
  }
  if (process.env.TANGI_MIGRATION_KEEP !== "1") rmSync(root, { recursive: true, force: true });
} catch (error) {
  console.error("Qualification failed; fixture retained:", root);
  throw error;
}
