import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const source = fileURLToPath(new URL(".", import.meta.url));
const cli = resolve(process.argv[2] ?? "target/ci/tangi");
const tsc = resolve("node_modules/typescript/bin/tsc");
const work = mkdtempSync(join(tmpdir(), "tangi-everyday-"));
const run = (bin, args, cwd = work) => execFileSync(bin, args, { cwd, stdio: "inherit" });
const flags = ["--module", "nodenext", "--target", "es2023", "--strict", "--exactOptionalPropertyTypes", "--noUncheckedIndexedAccess"];
try {
  const packages = join(work, "node_modules/@everyday");
  for (const name of ["catalog", "checkout"]) {
    const dir = join(packages, name);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "package.json"), JSON.stringify({
      name: "@everyday/" + name, type: "module",
      exports: { ".": { types: "./dist/index.d.ts", import: "./dist/index.js" } },
    }));
    const file = name === "catalog" ? "index.ts" : "index.tg";
    cpSync(join(source, name, file), join(dir, file));
    if (name === "catalog") {
      run(process.execPath, [tsc, ...flags, "--declaration", "--outDir", "dist", file], dir);
    } else {
      cpSync(join(source, name, "pricing.tg"), join(dir, "pricing.tg"));
      run(cli, ["fmt", "--check", "."], dir);
      run(cli, ["check", "."], dir);
      run(cli, ["build", ".", "--emit", "js", "--out-dir", "dist"], dir);
    }
  }
  cpSync(join(source, "consumer.mts"), join(work, "consumer.mts"));
  run(process.execPath, [tsc, ...flags, "consumer.mts"]);
  for (const host of [process.execPath, "bun"]) run(host, ["consumer.mjs"]);
} finally {
  rmSync(work, { recursive: true, force: true });
}
