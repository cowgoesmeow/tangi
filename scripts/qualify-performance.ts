// Separate from the fast nine budgets. Never calibrate using the candidate.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { calibrate, decide, parseCalibration, type Observations } from "./scale-budget";
import { pairedCpus } from "./performance-budget";
import { scaleFixture, sharedWatch } from "./performance-scale";
const [mode, released, candidateOrReport, reportPath] = process.argv.slice(2);
assert((mode === "calibrate" || mode === "compare") && released && candidateOrReport && (mode !== "compare" || reportPath), "usage: qualify:performance calibrate <released> <calibration.json> | compare <released> <candidate> <calibration.json>");
const pairs = Number(process.env.TANGI_PERF_PAIRS ?? 6);
assert(Number.isSafeInteger(pairs) && pairs >= 6 && pairs % 2 === 0, "expected at least six even pairs");
const affinity = readFileSync("/proc/self/status", "utf8").match(/^Cpus_allowed_list:\s*(\S+)/m);
assert(affinity);
const cpus = pairedCpus(affinity[1]);
execFileSync("taskset", ["-apc", cpus, String(process.pid)]);
delete process.env.TANGI_SERVICE;
const baseline = resolve(released), candidate = mode === "calibrate" ? baseline : resolve(candidateOrReport);
const version = (binary: string) => execFileSync(binary, ["--version"], { encoding: "utf8" }).trim();
const control = version(baseline);
assert(/^(?:tangi|floe) \d+\.\d+\.\d+/.test(control), "expected a released control");
const calibration = mode === "compare" ? parseCalibration(JSON.parse(readFileSync(reportPath, "utf8"))) : undefined;
if (mode === "compare") assert.equal(calibration!.control, control, "calibration must match released control");
const before: Observations = {}, after: Observations = {};
async function measure(binary: string, samples: Observations) {
  const root = mkdtempSync(join(tmpdir(), "tangi-scale-"));
  const record = (key: string, value: number) => (samples[key] ??= []).push(value);
  try {
    writeFileSync(join(root, "package.json"), '{"type":"module"}');
    const extension = version(binary).startsWith("floe ") ? "fl" : "tg";
    scaleFixture(root, 1000, extension);
    const build = () => execFileSync(binary, ["build", "src", "--emit", "js", "--out-dir", "lib"], { cwd: root, stdio: "pipe", timeout: 180000 });
    let started = performance.now(); build(); record("directory_first_ms", performance.now() - started);
    started = performance.now(); build(); record("directory_repeat_ms", performance.now() - started);
    for (let n = 1; n < 1000; n++) assert(readFileSync(join(root, `lib/file-${n}.js`), "utf8").includes(`use${n}(`));
    record("incremental_watch_ms", await sharedWatch(binary, root, 1000, extension));
    // Independent sessions: many-buffer edit latency must not include sustained
    // dependency churn, and churn must retain its established 120-trial duration.
    const many = JSON.parse(execFileSync(process.execPath, ["tests/lsp/bench_edits.ts", binary], { encoding: "utf8", timeout: 600000,
      env: { ...process.env, TANGI_LSP_AMBIENT: "1", TANGI_LSP_DEPENDENCY_CHANGES: "0", TANGI_LSP_DOCUMENTS: "64", TANGI_LSP_TRIALS: "5", TANGI_LSP_TIMEOUT_MS: "590000" } }));
    record("open_documents_peak_kib", many.peakKiB);
    record("open_documents_edit_ms", Math.max(...many.tailMs));
    const churn = JSON.parse(execFileSync(process.execPath, ["tests/lsp/bench_edits.ts", binary], { encoding: "utf8", timeout: 600000,
      env: { ...process.env, TANGI_LSP_AMBIENT: "1", TANGI_LSP_DEPENDENCY_CHANGES: "1", TANGI_LSP_DOCUMENTS: "1", TANGI_LSP_TRIALS: "120", TANGI_LSP_TIMEOUT_MS: "590000" } }));
    record("dependency_churn_peak_kib", churn.peakKiB);
    record("dependency_churn_ms", Math.max(...churn.dependencyEditMs));
    const generated = JSON.parse(execFileSync("node", ["scripts/generated-performance.mjs"], { encoding: "utf8", timeout: 180000,
      // Keep short functions off the JIT tier-up boundary and prevent caller
      // overrides from comparing different batch sizes against a saved control.
      env: { ...process.env, TANGI: binary, TANGI_BASELINE: "", TANGI_BENCH_CALLS: "32768", TANGI_BENCH_ROUNDS: "15" } }));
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
const result = mode === "compare" ? decide(calibration!, before, after, pairs) : calibrate(control, before, after, pairs);
if (mode === "calibrate") writeFileSync(candidateOrReport, JSON.stringify(result, null, 2) + "\n");
console.log(JSON.stringify({ control, candidate: version(candidate), cpus, pairs, before, after, result }, null, 2));
if (Array.isArray(result) && result.some(item => item.regression)) process.exitCode = 1;
