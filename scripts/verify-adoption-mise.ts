// Opt-in external rehearsal. Uses an already staged, checksummed native installation.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const [version, installation] = process.argv.slice(2);
assert(version, "usage: bun scripts/verify-adoption-mise.ts <version> [staged-install-directory]");
assert.match(version, /^\d+\.\d+\.\d+$/, "Tangi candidates use plain semver");
const root = mkdtempSync(join(tmpdir(), "tangi-mise-adoption-"));
try {
  const env = { ...process.env };
  for (const key of Object.keys(env)) if (key.startsWith("MISE_")) delete env[key];
  for (const name of ["DATA", "CACHE", "CONFIG", "STATE"])
    env[`MISE_${name}_DIR`] = join(root, name);
  const run = (cwd: string, command: string, ...args: string[]) =>
    execFileSync(command, args, { cwd, env, encoding: "utf8" }).trim();
  const spec = `github:cowgoesmeow/tangi-releases@${version}`;
  if (installation) run(root, "mise", "link", spec, resolve(installation));
  else run(root, "mise", "install", spec);
  const tangi = (cwd: string, ...args: string[]) =>
    run(cwd, "mise", "exec", spec, "--", "tangi", ...args);
  assert.equal(tangi(root, "--version"), `tangi ${version}`);
  for (const kind of ["application", "library"]) {
    const dir = join(root, kind);
    mkdirSync(join(dir, "src"), { recursive: true });
    writeFileSync(
      join(dir, "package.json"),
      JSON.stringify({
        name: `@local/${kind}`,
        version: "1.0.0",
        type: "module",
        private: true,
        devDependencies: { typescript: "6.0.3" },
      }),
    );
    writeFileSync(join(dir, "src/existing.ts"), "export const existing = 21;\n");
    const before = readFileSync(join(dir, "src/existing.ts"), "utf8");
    writeFileSync(join(dir, "src/added.tg"), "export fn twice(n: number): number { n * 2 }\n");
    tangi(dir, "add", "imports", "--dry-run");
    tangi(dir, "add", "imports");
    run(dir, "bun", "install");
    tangi(dir, "build");
    writeFileSync(
      join(dir, "consumer.ts"),
      'import { twice } from "#tangi/added"; import { existing } from "./src/existing.ts"; const answer: number = twice(existing); if (answer !== 42) throw Error(String(answer)); console.log(answer);\n',
    );
    run(
      dir,
      "bun",
      "x",
      "tsc",
      "--strict",
      "--module",
      "NodeNext",
      "--allowImportingTsExtensions",
      "--noEmit",
      "consumer.ts",
    );
    assert.equal(run(dir, "node", "--experimental-strip-types", "consumer.ts"), "42");
    assert.equal(readFileSync(join(dir, "src/existing.ts"), "utf8"), before);
    const steps = ["add module", "preview imports", "tangi add imports", "bun install", "tangi build", "import public alias"];
    if (kind === "library") {
      steps.push("set files and exports", "pack library", "install tarball", "import package root");
      const manifest = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
      manifest.files = ["dist"];
      // The alias is authoritative for the generated output layout.
      const mapping = manifest.imports["#tangi/*"];
      const target = typeof mapping === "string" ? mapping : mapping.default;
      manifest.exports = {
        ".": {
          types: target.replace("*", "added").replace(/\.js$/, ".d.ts"),
          import: target.replace("*", "added"),
        },
      };
      writeFileSync(join(dir, "package.json"), JSON.stringify(manifest));
      run(dir, "bun", "pm", "pack", "--filename", join(root, "library.tgz"));
      const consumer = join(root, "external-library-consumer");
      mkdirSync(consumer);
      writeFileSync(
        join(consumer, "package.json"),
        JSON.stringify({
          type: "module",
          dependencies: { "@local/library": "file:../library.tgz" },
          devDependencies: { typescript: "6.0.3" },
        }),
      );
      writeFileSync(
        join(consumer, "app.ts"),
        'import { twice } from "@local/library"; const n: number = twice(21); if (n !== 42) throw Error(String(n)); console.log(n);',
      );
      run(consumer, "bun", "install");
      run(consumer, "bun", "x", "tsc", "--strict", "--module", "NodeNext", "--noEmit", "app.ts");
      assert.equal(run(consumer, "node", "--experimental-strip-types", "app.ts"), "42");
    }
    console.log(JSON.stringify({ kind, manualSteps: steps.length, steps, outputOwner: join(dir, "dist"), cacheOwner: join(dir, ".tangi"), installer: env.MISE_DATA_DIR }));
  }
  console.log(
    installation ? "Staged mise link, not a published install" : "Published mise installation",
  );
} finally {
  rmSync(root, { recursive: true, force: true });
}
