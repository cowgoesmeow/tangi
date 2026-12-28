// Networked Linux release gate. Keep the generated apps for browser verification.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { version } from "../integrations/core/package.json";

const repo = resolve(import.meta.dir, "..");
const packs = join(repo, "dist/linux-x64");
const sums = join(packs, "SHA256SUMS");
const bun = process.execPath;
const run = (cwd: string, ...args: string[]) => execFileSync(bun, args, { cwd, stdio: "inherit" });

run(repo, "run", "dist:verify");
const first = readFileSync(sums, "utf8");
run(repo, "run", "dist:pack");
assert.equal(readFileSync(sums, "utf8"), first, "repeat packaging changed release checksums");
execFileSync("sha256sum", ["-c", "SHA256SUMS"], { cwd: packs, stdio: "inherit" });

const root = mkdtempSync(join(tmpdir(), "floe-adoption-"));
const tools = join(root, "tools");
const apps = join(root, "apps");
console.log("Adoption directory:", root);
mkdirSync(tools);
writeFileSync(join(tools, "package.json"), JSON.stringify({ private: true, devDependencies: {
  "@floeorg/cli": "file:" + join(packs, `cli-${version}.tgz`),
} }));
run(tools, "install", "--ignore-scripts");
const bin = join(tools, "node_modules/.bin");
process.env.PATH = bin + ":" + process.env.PATH;
assert.equal(execFileSync("floe", ["--version"], { cwd: tools, encoding: "utf8" }).trim(), `floe ${version}`);
run(root, join(repo, "scripts/verify-templates.ts"));
run(root, join(repo, "scripts/verify-react.ts"), apps);
run(root, join(repo, "scripts/verify-refresh.ts"), apps);
run(root, join(repo, "scripts/verify-adoption-debug.ts"));
const previous = process.env.FLOE_PREVIOUS_BIN;
const staged = process.env.FLOE_STAGED_INSTALL;
assert(previous, "Set FLOE_PREVIOUS_BIN to the verified 0.36.0-privfloe.2 compiler");
assert(staged, "Set FLOE_STAGED_INSTALL to the candidate native installation for isolated mise rehearsal");
run(root, join(repo, "scripts/verify-adoption-mise.ts"), version, resolve(staged));
run(root, join(repo, "scripts/verify-adoption-rollback.ts"), resolve(previous), join(bin, "floe"));
console.log(`For browser checks: export PATH="${bin}:$PATH"; cd "${apps}/new tanstack"; bun run dev`);
