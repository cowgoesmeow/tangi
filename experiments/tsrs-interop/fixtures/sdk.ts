import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";

const cli = resolve(process.env.TANGI ?? "target/ci/tangi");

export function build(dir: string, sdk: string, tsc = ["-p", "."]) {
  process.chdir(dir);
  const options = { stdio: "inherit", timeout: 30000 } as const;
  execFileSync(cli, ["fmt", "--check", "main.tg"], options);
  execFileSync(cli, ["check", "main.tg"], options);
  execFileSync(cli, ["build", "main.tg"], options);
  copyFileSync(sdk, ".tangi/" + sdk);
  for (const compiler of ["typescript-5-9", "typescript-6", "typescript"]) {
    execFileSync(process.execPath, [`../../node_modules/${compiler}/bin/tsc`, ...tsc,
      "--exactOptionalPropertyTypes", "--noUncheckedIndexedAccess"], options);
  }
}

export function reject(cases: [string, string, string?, number?][]) {
  const source = readFileSync("main.tg", "utf8");
  const file = ".tangi/invalid.tg";
  try {
    for (const [call, bad, code = "TS2345", offset = bad.indexOf("(") + 1] of cases) {
      const index = source.indexOf(call);
      assert.notEqual(index, -1, call);
      const before = source.slice(0, index).split("\n");
      const column = before.at(-1)!.length + offset + 1;
      writeFileSync(file, source.replace(call, bad));
      const result = spawnSync(cli, ["check", file], { encoding: "utf8", timeout: 30000 });
      const text = (result.stdout + result.stderr).replace(/\x1b\[[0-9;]*m/g, "");
      assert.equal(result.status, 1, text);
      assert(text.includes(`[${code}]`) && text.includes(`invalid.tg:${before.length}:${column}`) && text.includes(bad), text);
    }
  } finally { rmSync(file, { force: true }); }
}
