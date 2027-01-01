// Existing verified compiler paths, no download or deployment.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
const [oldArg, newArg] = process.argv.slice(2);
assert(
  oldArg && newArg,
  "usage: bun scripts/verify-adoption-rollback.ts <previous-cli> <candidate-cli>",
);
const previous = resolve(oldArg),
  candidate = resolve(newArg);
const root = mkdtempSync(join(tmpdir(), "tangi-rollback-"));
try {
  const app = join(root, "app"),
    saved = join(root, "previous");
  mkdirSync(join(app, "src"), { recursive: true });
  writeFileSync(
    join(app, "package.json"),
    JSON.stringify({ type: "module", devDependencies: { typescript: "6.0.3" } }),
  );
  writeFileSync(join(app, "src/index.tg"), "export fn twice(n: number): number { n * 2 }\n");
  execFileSync("bun", ["install"], { cwd: app, stdio: "inherit" });
  writeFileSync(
    join(app, "consumer.ts"),
    'import { twice } from "./dist/index.js"; const n: number = twice(21); if (n !== 42) throw Error(String(n)); console.log(n);\n',
  );
  const build = (cli: string) =>
    execFileSync(cli, ["build", "src", "--emit", "js", "--out-dir", "dist"], {
      cwd: app,
      stdio: "inherit",
    });
  const consume = () => {
    execFileSync(
      "bun",
      ["x", "tsc", "--strict", "--module", "NodeNext", "--noEmit", "consumer.ts"],
      { cwd: app, stdio: "inherit" },
    );
    assert.equal(
      execFileSync("node", ["--experimental-strip-types", "consumer.ts"], {
        cwd: app,
        encoding: "utf8",
      }).trim(),
      "42",
    );
  };
  const previousVersion = execFileSync(previous, ["--version"], { encoding: "utf8" }).trim();
  const candidateVersion = execFileSync(candidate, ["--version"], { encoding: "utf8" }).trim();
  assert.equal(previousVersion, "tangi 0.51.0", "Use the published Tangi control");
  assert.equal(candidateVersion, "tangi 0.52.0", "Use the Tangi candidate");
  build(previous);
  consume();
  cpSync(app, saved, { recursive: true, filter: (path) => !path.includes("node_modules") });
  const api = readFileSync(join(app, "dist/index.d.ts"));
  const lock = readFileSync(join(app, "bun.lock"));
  rmSync(join(app, "dist"), { recursive: true });
  build(candidate);
  // 0.52 adds a declaration map; the API preceding the link must be byte-identical.
  assert.equal(
    readFileSync(join(app, "dist/index.d.ts"), "utf8"),
    api.toString() + "//# sourceMappingURL=index.d.ts.map",
    "Compatible upgrade changed API or dropped the declaration map link",
  );
  assert.deepEqual(
    JSON.parse(readFileSync(join(app, "dist/index.d.ts.map"), "utf8")).sources,
    ["../src/index.tg"],
  );
  assert.deepEqual(readFileSync(join(app, "bun.lock")), lock);
  consume();
  writeFileSync(join(app, "src/index.tg"), "export fn twice(n: string): string { n }\n");
  build(candidate);
  const broken = spawnSync(
    "bun",
    ["x", "tsc", "--strict", "--module", "NodeNext", "--noEmit", "consumer.ts"],
    { cwd: app, encoding: "utf8" },
  );
  assert.equal(broken.error, undefined);
  assert.notEqual(broken.status, 0);
  assert.match(broken.stdout + broken.stderr, /TS(2345|2322)/);
  for (const file of ["src", "dist", "package.json", "bun.lock"]) {
    rmSync(join(app, file), { recursive: true, force: true });
    cpSync(join(saved, file), join(app, file), { recursive: true });
  }
  assert.deepEqual(readFileSync(join(app, "dist/index.d.ts")), api);
  assert.deepEqual(readFileSync(join(app, "bun.lock")), lock);
  consume(); // Restored artifact executes before the old compiler rebuilds it.
  build(previous);
  consume();
  assert.deepEqual(readFileSync(join(app, "dist/index.d.ts")), api);
  console.log(
    JSON.stringify({
      previousVersion,
      candidateVersion,
      result: "compatible upgrade, breaking caller rejection, lock/API/artifact/compiler rollback",
    }),
  );
} finally {
  rmSync(root, { recursive: true, force: true });
}
