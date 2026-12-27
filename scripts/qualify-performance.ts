// Separate from the fast nine budgets. Never calibrate using the candidate.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync, watch } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { calibrate, decide, type Calibration, type Observations } from "./scale-budget";
import { pairedCpus } from "./performance-budget";
const [mode, released, candidateOrReport, reportPath] = process.argv.slice(2);
assert((mode === "calibrate" || mode === "compare") && released && candidateOrReport && (mode !== "compare" || reportPath), "usage: qualify:performance calibrate <released> <calibration.json> | compare <released> <candidate> <calibration.json>");
const pairs = Number(process.env.FLOE_PERF_PAIRS ?? 6);
assert(Number.isSafeInteger(pairs) && pairs >= 6 && pairs % 2 === 0, "expected at least six even pairs");
const affinity = readFileSync("/proc/self/status", "utf8").match(/^Cpus_allowed_list:\s*(\S+)/m);
assert(affinity);
const cpus = pairedCpus(affinity[1]);
execFileSync("taskset", ["-apc", cpus, String(process.pid)]);
delete process.env.FLOE_SERVICE;
const baseline = resolve(released), candidate = mode === "calibrate" ? baseline : resolve(candidateOrReport);
const version = (binary: string) => execFileSync(binary, ["--version"], { encoding: "utf8" }).trim();
const control = version(baseline);
assert(/^floe \d+\.\d+\.\d+/.test(control), "expected a released control");
const calibration: Calibration | undefined = mode === "compare" ? JSON.parse(readFileSync(reportPath, "utf8")) : undefined;
if (calibration) assert.equal(calibration.control, control, "calibration must match released control");
const before: Observations = {}, after: Observations = {};
async function measure(binary: string, samples: Observations) {
  const root = mkdtempSync(join(tmpdir(), "floe-scale-"));
  const record = (key: string, value: number) => (samples[key] ??= []).push(value);
  try {
    writeFileSync(join(root, "package.json"), '{"type":"module"}');
    mkdirSync(join(root, "src"));
    for (let i = 0; i < 128; i++) writeFileSync(join(root, `src/module${i}.fl`), `export fn value(x: number): number { x + ${i} }\n`);
    const build = () => execFileSync(binary, ["build", "src", "--emit", "js", "--out-dir", "lib"], { cwd: root, stdio: "pipe", timeout: 60000 });
    let started = performance.now(); build(); record("directory_first_ms", performance.now() - started);
    started = performance.now(); build(); record("directory_repeat_ms", performance.now() - started);
    const output = join(root, "lib/module0.js");
    const child = spawn(binary, ["watch", "src", "--emit", "js", "--out-dir", "lib"], { cwd: root, stdio: ["ignore", "ignore", "inherit"] });
    try {
      async function change(marker: number) {
        const start = performance.now();
        const completion = Promise.withResolvers<void>();
        const timer = setTimeout(() => { observer.close(); completion.reject(new Error("watch emission timed out")); }, 60000);
        const observer = watch(join(root, "lib"), () => {
          try { if (!readFileSync(output, "utf8").includes(String(marker))) return; } catch { return; }
          clearTimeout(timer); observer.close(); completion.resolve();
        });
        writeFileSync(join(root, "src/module0.fl"), `export fn value(x: number): number { x + ${marker} }\n`);
        await completion.promise;
        return performance.now() - start;
      }
      // Initial emission is acknowledged before measuring an incremental edit.
      await change(918273); record("incremental_watch_ms", await change(918274));
    } finally {
      if (child.exitCode === null && child.signalCode === null) {
        const exited = Promise.withResolvers<void>();
        child.once("exit", () => exited.resolve());
        child.kill();
        await exited.promise;
      }
    }
    const lsp = JSON.parse(execFileSync(process.execPath, ["tests/lsp/bench_edits.ts", binary], { encoding: "utf8", timeout: 120000,
      env: { ...process.env, FLOE_LSP_AMBIENT: "1", FLOE_LSP_DEPENDENCY_CHANGES: "1", FLOE_LSP_DOCUMENTS: "64", FLOE_LSP_TIMEOUT_MS: "110000" } }));
    record("open_documents_peak_kib", lsp.peakKiB);
    record("dependency_churn_rss_kib", lsp.rssKiB);
    record("dependency_churn_ms", Math.max(...lsp.dependencyEditMs));
    const generated = JSON.parse(execFileSync("node", ["scripts/generated-performance.mjs"], { encoding: "utf8", timeout: 180000,
      env: { ...process.env, FLOE: binary, FLOE_BASELINE: "" } }));
    for (const variant of generated.workloads.variants.filter((v: { label: string }) => v.label === "compiled")) {
      for (const sample of variant.cases) record(`generated_${sample.name}_ms`, sample.median_ms);
      record("generated_bundle_bytes", variant.bundle_bytes);
    }
  } finally { rmSync(root, { recursive: true, force: true }); }
}
for (let pair = 0; pair < pairs; pair++) {
  const order = pair % 2 ? [[candidate, after], [baseline, before]] as const : [[baseline, before], [candidate, after]] as const;
  for (const [binary, samples] of order) await measure(binary, samples);
}
const result = calibration ? decide(calibration, before, after, pairs) : calibrate(control, before, after, pairs);
if (mode === "calibrate") writeFileSync(candidateOrReport, JSON.stringify(result, null, 2) + "\n");
console.log(JSON.stringify({ control, candidate: version(candidate), cpus, pairs, before, after, result }, null, 2));
if (Array.isArray(result) && result.some(item => item.regression)) process.exitCode = 1;
