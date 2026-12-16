import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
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

// Collect the target's actual normal dependencies, not every workspace/dev crate.
function notices() {
  const tree = cargo("tree", "-p", "floe", "--target", host, "-e", "normal", "--prefix", "none", "--format", "{p}");
  const required = new Set(tree.split("\n").map(line => line.split(" ", 2).join(" ")));
  const { packages } = JSON.parse(cargo("metadata", "--format-version", "1", "--filter-platform", host));
  const texts = new Map<string, string[]>();
  for (const pkg of packages) {
    const id = pkg.name + " v" + pkg.version;
    if (!required.delete(id) || !pkg.source) continue;
    const dir = dirname(pkg.manifest_path);
    const files = readdirSync(dir).sort().filter(f => /^(license|licence|notice|copying|copyright)/i.test(f) && statSync(join(dir, f)).isFile());
    const paths = files.map(f => join(dir, f));
    // These MIT crates omit the repository license from their crates.io archives.
    if (!files.length) {
      const repo = new URL(pkg.repository).pathname;
      const name = repo.startsWith("/oxc-project/") ? "oxc" : repo === "/Nugine/simd" ? "simd" : repo === "/ebkalderon/tower-lsp" ? "tower-lsp" : null;
      assert(name && pkg.license.includes("MIT"), "No license found for " + id);
      paths.push("scripts/licenses/" + name + "-MIT");
    }
    const text = paths.map(read).join("\n");
    assert(text.trim(), "Empty notice for " + id);
    const group = texts.get(text) ?? [];
    group.push(id + " — " + pkg.license);
    texts.set(text, group);
  }
  assert.equal(required.size, 0, "Unaccounted crates: " + [...required]);
  return [...texts].map(([text, ids]) => ids.sort().join("\n") + "\n\n" + text).sort().join("\n\n");
}

assert(run("rustc", ["-vV"]).includes("host: " + host), "This package targets Linux x64 glibc only");
assert.equal("bun@" + Bun.version, JSON.parse(read("package.json")).packageManager);
cargo("build", "--release", "-p", "floe", "--target", host);
const binary = join(target, host, "release/floe");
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
  run("install", ["-s", "-m755", binary, join(cli, "floe")]);
  writeFileSync(join(cli, "THIRD-PARTY-NOTICES"), notices());
  pack("cli", { name: "@floeorg/cli", version, private: true, license: "MIT", os: ["linux"], cpu: ["x64"],
    libc: ["glibc"], bin: { floe: "./floe" }, files: ["floe", "THIRD-PARTY-NOTICES"] }, cli);
  for (const name of ["core", "bun-plugin", "vite-plugin", "esbuild-plugin", "rolldown-plugin"]) {
    const source = join("integrations", name);
    const manifest = JSON.parse(read(join(source, "package.json")));
    assert.equal(manifest.version, version, name + " must match the CLI");
    assert.equal(manifest.private, true, name + " must be a private fork package");
    delete manifest.repository;
    delete manifest.homepage;
    delete manifest.scripts;
    delete manifest.devDependencies;
    if (manifest.dependencies?.["@floeorg/core"] === "workspace:*") manifest.dependencies["@floeorg/core"] = version;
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
