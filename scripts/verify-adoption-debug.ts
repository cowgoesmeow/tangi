// Opt-in: public JS/TS boundary, source-map stack, then source-free execution.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const root = mkdtempSync(join(tmpdir(), "floe-debug-"));
try {
  const producer = join(root, "producer"),
    deployed = join(root, "deployed");
  mkdirSync(join(producer, "src"), { recursive: true });
  writeFileSync(join(producer, "package.json"), '{"type":"module"}');
  writeFileSync(
    join(producer, "src/foreign.ts"),
    'export function fail(): number { throw new Error("mixed-language-failure"); }\n',
  );
  writeFileSync(
    join(producer, "src/index.fl"),
    'import trusted { fail } from "./foreign"\nexport fn invoke(): number { fail() }\nexport fn answer(): number { 42 }\n',
  );
  execFileSync("floe", ["build", "src", "--emit", "js", "--out-dir", "dist"], {
    cwd: producer,
    stdio: "inherit",
  });
  execFileSync("bun", ["add", "--dev", "typescript@6.0.3"], { cwd: producer, stdio: "inherit" });
  execFileSync(
    "bun",
    [
      "x",
      "tsc",
      "--module",
      "NodeNext",
      "--target",
      "ES2022",
      "--sourceMap",
      "--outDir",
      "dist",
      "src/foreign.ts",
    ],
    { cwd: producer, stdio: "inherit" },
  );
  cpSync(join(producer, "dist"), deployed, { recursive: true });
  writeFileSync(join(deployed, "package.json"), '{"type":"module"}');
  writeFileSync(join(deployed, "debug.mjs"), 'import { invoke } from "./index.js"; invoke();\n');
  const failure = spawnSync("node", ["--enable-source-maps", "debug.mjs"], {
    cwd: deployed,
    encoding: "utf8",
  });
  assert.equal(failure.error, undefined);
  assert.notEqual(failure.status, 0);
  assert.match(failure.stderr, /mixed-language-failure/);
  assert.match(failure.stderr, /foreign\.ts:1:/);
  assert.match(failure.stderr, /index\.fl:2:/);
  rmSync(producer, { recursive: true });
  writeFileSync(
    join(deployed, "run.mjs"),
    'import { answer } from "./index.js"; console.log(answer());\n',
  );
  const node = Bun.which("node")!;
  assert.equal(
    execFileSync(node, ["run.mjs"], { cwd: deployed, env: { PATH: "" }, encoding: "utf8" }).trim(),
    "42",
  );
  console.log("PASS mixed-language maps and source/compiler-free runtime");
} finally {
  rmSync(root, { recursive: true, force: true });
}
