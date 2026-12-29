import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { notices } from "./notices";
import { createHash } from "node:crypto";

const root = resolve(import.meta.dir, "..");
process.chdir(root);
const target = resolve(process.env.CARGO_TARGET_DIR ?? "target");
const out = join(root, "dist", "linux-x64");
const host = "x86_64-unknown-linux-gnu";
const run = (cmd: string, args: string[], cwd = root) => execFileSync(cmd, args, {
  cwd, encoding: "utf8", maxBuffer: 32 * 1024 * 1024, stdio: ["ignore", "pipe", "inherit"],
}).trim();
const cargo = (...args: string[]) => run("cargo", [...args, "--locked"]);
const read = (file: string) => readFileSync(file, "utf8");

assert(run("rustc", ["-vV"]).includes("host: " + host), "This package targets Linux x64 glibc only");
assert.equal("bun@" + Bun.version, JSON.parse(read("package.json")).packageManager);
// Use identical source paths for local installer pins and the tagged rebuild.
process.env.CARGO_ENCODED_RUSTFLAGS = [
  `--remap-path-prefix=${process.env.HOME}=/build/home`,
  `--remap-path-prefix=${root}=/build/tangi/source`,
].join("\x1f");
cargo("build", "--release", "-p", "tangi", "--target", host);
const binary = join(target, host, "release/tangi");
const version = run(binary, ["--version"]).split(" ")[1];
run("bun", ["run", "--filter", "./integrations/*", "build"]);
mkdirSync(out, { recursive: true });
const temp = mkdtempSync(join(out, ".stage-"));
const sums: string[] = [];
function pack(name: string, manifest: object, dir: string) {
  writeFileSync(join(dir, "package.json"), JSON.stringify(manifest, null, 2) + "\n");
  copyFileSync("LICENSE", join(dir, "LICENSE"));
  const file = name + "-" + version + ".tgz";
  run("bun", ["pm", "pack", "--quiet", "--filename", join(temp, file)], dir);
  const hash = createHash("sha256").update(readFileSync(join(temp, file))).digest("hex");
  sums.push(hash + "  " + file);
}
try {
  const cli = join(temp, "cli");
  mkdirSync(cli);
  run("install", ["-s", "-m755", binary, join(cli, "tangi")]);
  writeFileSync(join(cli, "THIRD-PARTY-NOTICES"), notices(host));
  pack("cli", { name: "@tangilang/cli", version, private: true, license: "MIT", os: ["linux"], cpu: ["x64"],
    libc: ["glibc"], bin: { tangi: "./tangi" }, files: ["tangi", "THIRD-PARTY-NOTICES"] }, cli);
  for (const name of ["core", "bun-plugin", "vite-plugin", "esbuild-plugin", "rolldown-plugin"]) {
    const source = join("integrations", name);
    const manifest = JSON.parse(read(join(source, "package.json")));
    assert.equal(manifest.version, version, name + " must match the CLI");
    assert.equal(manifest.private, true, name + " must be a private Tangi package");
    delete manifest.repository;
    delete manifest.homepage;
    delete manifest.scripts;
    delete manifest.devDependencies;
    if (manifest.dependencies?.["@tangilang/core"] === "workspace:*") manifest.dependencies["@tangilang/core"] = version;
    const dir = join(temp, name);
    mkdirSync(join(dir, "dist"), { recursive: true });
    for (const file of [manifest.main, manifest.types]) copyFileSync(join(source, file), join(dir, file));
    pack(name, manifest, dir);
  }
  for (const file of readdirSync(temp)) if (file.endsWith(".tgz")) copyFileSync(join(temp, file), join(out, file));
  writeFileSync(join(out, "SHA256SUMS"), sums.join("\n") + "\n");
  console.log(out, version);
} finally {
  rmSync(temp, { recursive: true, force: true });
}
