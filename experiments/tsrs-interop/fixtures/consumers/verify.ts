import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync, writeFileSync, rmSync, copyFileSync } from "node:fs";
import { resolve } from "node:path";

const cli = resolve(process.env.FLOE ?? "target/ci/floe");
process.chdir(import.meta.dir);
const run = (command: string, ...args: string[]) => execFileSync(command, args, { stdio: "inherit", timeout: 30000 });
run(cli, "fmt", "--check", "main.fl");
run(cli, "check", "main.fl");
run(cli, "build", "main.fl");
run(process.execPath, "../../node_modules/typescript/bin/tsc", "-p", ".");
copyFileSync("sdk.ts", ".floe/sdk.ts");
const api = await import("./.floe/main.ts");
assert.equal(api.kysely(7), "RawNode:Ada:7");
assert.equal(api.drizzle("Lin"), "people:Lin");
assert.equal(api.zustand(2), 2);
assert.equal(api.zustand(-1), 1);
assert.equal(await api.ai("hello"), "hello!");
assert.equal(api.effect(21), 42);
const source = readFileSync("main.fl", "utf8");
const file = ".floe/invalid.fl";
try {
  for (const [call, invalid] of [["selected(id)", 'selected("bad")'], ["inserted(name)", "inserted(1)"],
    ["increment(step)", 'increment("bad")'], ["stream(text)", "stream(1)"], ["doubled(value)", 'doubled("bad")']]) {
    assert(source.includes(call));
    const line = source.slice(0, source.indexOf(call)).split("\n").length;
    writeFileSync(file, source.replace(call, invalid));
    const bad = spawnSync(cli, ["check", file], { encoding: "utf8", timeout: 30000 });
    const message = bad.stderr.replace(/\x1b\[[0-9;]*m/g, "");
    assert.equal(bad.status, 1, message);
    assert.match(message, /TS2345|E001/);
    assert(message.includes("invalid.fl:" + line + ":") && message.includes(invalid), message);
  }
} finally { rmSync(file, { force: true }); }
console.log("PASS: five typed projections, runtime values and invalid Floe arguments");
