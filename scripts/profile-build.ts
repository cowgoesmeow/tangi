// Supplemental attribution only. Never enable tracing inside the paired budgets.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { scaleFixture } from "./performance-scale";

const compiler = resolve(process.argv[2]);
const root = mkdtempSync(join(tmpdir(), "tangi-attribution-"));
function profile(label: string) {
  const start = performance.now();
  const run = Bun.spawnSync([compiler, "build", "src", "--emit", "js", "--out-dir", "lib", "--timings=json"], { cwd: root, maxBuffer: 16 << 20 });
  const wallMs = performance.now() - start;
  const stderr = run.stderr.toString();
  assert.equal(run.exitCode, 0, stderr);
  const report = JSON.parse(stderr.split("\n").find(line => line.startsWith("{"))!);
  const accounted = Object.values<number>(report.main_thread_ms).reduce((a,b) => a+b, 0);
  assert(Math.abs(report.total_ms - accounted - report.unattributed_ms) < 1e-5);
  const worker = Object.values<number>(report.worker_exclusive_ms).reduce((a,b) => a+b, 0);
  assert(Math.abs(worker - report.worker_time_ms) < 1e-5);
  console.log(JSON.stringify({ label, wallMs, ...report }));
  return report;
}
try {
  writeFileSync(join(root, "package.json"), '{"type":"module"}');
  scaleFixture(root);
  const first = profile("first");
  assert.equal(first.paths.checked.length, 1000);
  assert.equal(first.paths.emitted.length, 1000);
  assert(first.paths.ownership_checked.length >= 3000);
  const artifacts = Array.from({ length: 1000 }, (_, i) => ["js", "js.map", "d.ts"].map(suffix => join(root, "lib", "file-" + i + "." + suffix))).flat();
  const snapshot = () => artifacts.map(path => [statSync(path, { bigint:true }).mtimeNs, Bun.hash(readFileSync(path))]);
  const before = snapshot();
  const repeat = profile("repeat");
  assert.equal(repeat.counters.written_files, 0);
  assert.equal(repeat.counters.standalone_hits, 1);
  assert.equal(repeat.paths.checked?.length ?? 0, 0);
  assert.equal(repeat.paths.emitted?.length ?? 0, 0);
  assert(repeat.paths.ownership_checked.length >= 3000);
  assert.deepEqual(snapshot(), before);
  writeFileSync(join(root, "src/file-0.tg"), "export fn step(x: number): number { x + 1 }\n");
  const body = profile("body");
  for (const phase of ["checked", "emitted"]) {
    assert.equal(body.paths[phase].length, 1);
    assert.match(body.paths[phase][0], /file-0\.tg$/);
  }
  assert.equal(execFileSync(process.execPath, ["-e", "import('./lib/file-999.js').then(m=>console.log(m.use999(1)))"], { cwd: root, encoding:"utf8" }).trim(), "1001");
  // Widening the input is source-compatible, but changes the public declaration.
  writeFileSync(join(root, "src/file-0.tg"), "export fn step(x: number | null): number { 1 }\n");
  const signature = profile("signature");
  assert.equal(signature.paths.checked.length, 1000);
  assert.equal(signature.paths.emitted.length, 1000);
  assert.match(readFileSync(join(root, "lib/file-0.d.ts"), "utf8"), /null/);
  writeFileSync(join(root, "tangi.jsonc"), '{"runtime":"es"}');
  profile("configured");
  profile("configured-repeat");
} finally { rmSync(root, { recursive:true, force:true }); }
