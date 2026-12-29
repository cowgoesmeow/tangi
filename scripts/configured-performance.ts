// Focused CLI cold-path comparison. Setup/cache deletion are outside the timer.
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const size = Number(process.env.TANGI_COMPILER_SIZE ?? 64);
const rounds = Number(process.env.TANGI_COMPILER_ROUNDS ?? 3);
assert(Number.isInteger(size) && size >= 2 && size <= 100);
assert(Number.isInteger(rounds) && rounds >= 2 && rounds <= 10);
// Do not label an optimized installed RC1 versus an unoptimized candidate a speedup.
const profile = process.env.TANGI_PROFILE;
assert(profile && profile === process.env.TANGI_BASELINE_PROFILE,
  "Set TANGI_PROFILE and TANGI_BASELINE_PROFILE to the same actual Cargo profile/settings");
assert(process.env.TANGI_BASELINE && process.env.TANGI);
const results = [];
for (const binary of [process.env.TANGI_BASELINE!, process.env.TANGI!].map(binary => resolve(binary))) {
  const version = Bun.spawnSync([binary, "--version"]).stdout.toString().trim();
  for (const configured of [false, true]) {
    const root = mkdtempSync(join(tmpdir(), "tangi-configured-perf-"));
    const samples = [];
    try {
      mkdirSync(join(root, "src"));
      writeFileSync(join(root, "package.json"), '{"type":"module"}');
      if (configured) {
        writeFileSync(join(root, "tangi.jsonc"), '{"runtime":"es","types":["./globals.d.ts"]}');
        writeFileSync(join(root, "tsconfig.json"), '{"compilerOptions":{"strict":true,"target":"ES2022"}}');
        writeFileSync(join(root, "globals.d.ts"), 'declare const buildNumber: number;\n');
      }
      // Nested modules with imports, exported records and multiple public functions,
      // rather than a single huge literal or duplicated comment padding.
      writeFileSync(join(root, "src/base.tg"), 'export fn base(x: number): number { x + 1 }\n');
      let inputBytes = readFileSync(join(root, "src/base.tg")).length;
      for (let n = 1; n < size; n++) {
        mkdirSync(join(root, `src/group${n}`));
        const source = 'import { base } from "../base"\n' +
          (Number(version.match(/\b0\.(\d+)\./)?.[1]) < 36
            ? 'export type Row = { id: number, label: string }\n'
            : 'export struct Row { id: number, label: string }\n') +
          Array.from({ length: 16 }, (_, i) =>
            `export fn value${i}(row: Row): number { base(row.id) + ${configured ? "buildNumber" : n} + ${i} }\n`).join("");
        inputBytes += Buffer.byteLength(source);
        writeFileSync(join(root, `src/group${n}/index.tg`), source);
      }
      const invoke = (success = true) => {
        const start = performance.now();
        const result = Bun.spawnSync([binary, "build", "src", "--out-dir", "out"], {
          cwd: root, env: { ...process.env, TANGI_SERVICE: "" }, stdout: "pipe", stderr: "pipe",
        });
        const ms = performance.now() - start;
        assert.equal(result.exitCode === 0, success, result.stderr.toString());
        return ms;
      };
      for (let n = 0; n < rounds; n++) {
        rmSync(join(root, ".tangi/cache"), { recursive: true, force: true });
        // Reset artifacts and their ownership manifest as well: otherwise
        // repeated samples can skip publication despite a cold compiler cache.
        rmSync(join(root, "out"), { recursive: true, force: true });
        samples.push(invoke());
      }
      const output = join(root, "out/src/base.ts");
      assert.match(readFileSync(output, "utf8"), /x \+ 1/);
      // Leave receipts in place: source edits and ambient edits must still win.
      writeFileSync(join(root, "src/base.tg"), 'export fn base(x: number): number { x + 2 }\n');
      invoke();
      assert.match(readFileSync(output, "utf8"), /x \+ 2/);
      if (configured) {
        const before = readFileSync(output, "utf8");
        writeFileSync(join(root, "globals.d.ts"), 'declare const buildNumber: string;\n');
        invoke(false);
        assert.equal(readFileSync(output, "utf8"), before, "failed ambient edit published output");
        writeFileSync(join(root, "globals.d.ts"), 'declare const buildNumber: number;\n');
        invoke();
      }
      results.push({ binary, version, configured, inputBytes, samples_ms: samples,
        median_ms: [...samples].sort((a, b) => a - b)[Math.floor(samples.length / 2)] });
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  }
}
console.log(JSON.stringify({ size, rounds, profile,
  methodology: "Same-host sequential fresh-process builds; disk build/check cache and output tree (including ownership manifest) removed before every timed sample; setup excluded, OS caches not flushed; service disabled; identical compiler profile required. Source edit and configured ambient failure/recovery checked outside timing. No speed thresholds.", results }, null, 2));
