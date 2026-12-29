import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";

const dependencies = resolve(import.meta.dir, "../../node_modules");
const root = mkdtempSync(join(tmpdir(), "tangi-terminal-width-"));
const binary = resolve(Bun.which(process.env.TANGI ?? "tangi") ?? process.env.TANGI ?? "tangi");
const name = "fast-string-truncated-width";
const target = `node_modules/${name}`;
const copy = (from: string, to: string) => cpSync(from, join(root, to), { recursive: true, dereference: true });
const run = (cmd: string, ...args: string[]) => execFileSync(cmd, args, { cwd: root, stdio: "inherit" });
const tsc = (...args: string[]) => run("node", join(dependencies, "typescript/bin/tsc"), "--ignoreConfig",
  "--strict", "--exactOptionalPropertyTypes", "--module", "NodeNext", "--target", "ES2022", ...args);

console.log("Migration fixture:", root);
mkdirSync(join(root, "node_modules"));
symlinkSync(join(dependencies, "typescript"), join(root, "node_modules/typescript"));
writeFileSync(join(root, "package.json"), '{"type":"module","private":true}');
copy(join(dependencies, name), "original");
// Keep the real exports map, but never copy the original implementation to the candidate.
copy(join(dependencies, name, "package.json"), `${target}/package.json`);
copy(join(dependencies, "fast-string-width"), "node_modules/fast-string-width");
copy(join(import.meta.dir, "src"), "src");
copy(join(import.meta.dir, "consumer.ts"), "consumer.ts");
run(binary, "check", "src/width.tg");
run(binary, "build", "src", "--emit", "js", "--out-dir", "generated");
copy(join(root, "generated"), `${target}/dist`);
copy(join(root, "generated/width.d.ts"), "src/width.d.ts");
tsc("--declaration", "--outDir", `${target}/dist`, "src/index.ts");
for (const [from, to] of [["original", target], [target, "original"]]) {
  run(binary, "api", "snapshot", "-o", "api.json", "--entry", `.=${from}/dist/index.d.ts`);
  run(binary, "api", "check", "api.json", "--entry", `.=${to}/dist/index.d.ts`);
}
tsc("consumer.ts");
run("node", "consumer.js");
if (process.env.TANGI_MIGRATION_KEEP !== "1") rmSync(root, { recursive: true, force: true });
