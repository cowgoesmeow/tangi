// Local-only qualification; consumer sources and diagnostics never enter the repository.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repo = resolve(import.meta.dir, "../..");
const binary = resolve(Bun.which(process.env.TANGI ?? "tangi") ?? process.env.TANGI ?? "tangi");
const root = mkdtempSync(join(tmpdir(), "tangi-migration-qualification-"));
const dependencies = join(repo, "node_modules");
const write = (name: string, text: string) => writeFileSync(join(root, name), text);
const tscArgs = [join(dependencies, "typescript/bin/tsc"), "--ignoreConfig", "--strict", "--exactOptionalPropertyTypes", "--skipLibCheck", "--module", "NodeNext", "--target", "ES2022"];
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
  cpSync(join(dependencies, "typescript"), join(root, "node_modules/typescript"), { recursive: true, dereference: true });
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
    console.log("PASS disposable consumer workload: baseline runtime and strict TypeScript consumers (private diagnostics retained only in temp)");
  }
  if (process.env.TANGI_MIGRATION_KEEP !== "1") rmSync(root, { recursive: true, force: true });
} catch (error) {
  console.error("Qualification failed; fixture retained:", root);
  throw error;
}
