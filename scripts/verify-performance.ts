// Linux, same host and Cargo profile. Compare two binaries without changing the checkout.
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { createMessageConnection } from "vscode-jsonrpc/node";
import { compare, pairedCpus, type Metric, type Samples } from "./performance-budget";
import { deadline } from "./performance-baseline";

const [base, candidate = "target/ci/tangi"] = process.argv.slice(2);
assert(base, "usage: bun run verify:performance <baseline-binary> [candidate-binary]");
const rounds = Number(process.env.TANGI_PERF_PAIRS ?? 6);
assert(Number.isSafeInteger(rounds) && rounds >= 6 && rounds % 2 === 0, "use at least six pairs and an even count");
const allowed = readFileSync("/proc/self/status", "utf8").match(/^Cpus_allowed_list:\s*(\S+)/m);
assert(allowed, "missing Linux CPU affinity");
const cpus = pairedCpus(allowed[1]);
execFileSync("taskset", ["-apc", cpus, String(process.pid)]);
delete process.env.TANGI_SERVICE;
console.error(`Performance controls: CPUs ${cpus}, ${rounds} pairs, independent workspaces, staged executables`);
const root = mkdtempSync(join(tmpdir(), "tangi-perf-"));
const cases = Array.from({ length: 50 }, (_, i) => i);
interface Fixture { extension: string; languageId: string; source: (n: number) => string; binary: string; dir: string; runner: string; samples: Samples }

async function measure({ source, binary, dir, runner, samples, extension, languageId }: Fixture) {
  const mixed = (n: number) => `import trusted { identity } from "./identity"\n${source(n).replace("x +", "identity(x) +")}`;
  const file = join(dir, `main.${extension}`);
  const uri = pathToFileURL(file).href;
  const record = (key: Metric, value: number) => (samples[key] ??= []).push(value);
  const run = (input: string) => {
    writeFileSync(file, input);
    const start = performance.now();
    const output = execFileSync(binary, ["build", "--module-json", file], { cwd: dir, encoding: "utf8", timeout: 5000 });
    record("cold_build_ms", performance.now() - start);
    return JSON.parse(output).code as string;
  };
  const code = run(source(1));
  for (let i = 0; i < 4; i++) run(source(i));
  for (let i = 0; i < 4; i++) {
    const start = performance.now();
    const checked = spawnSync(binary, ["check", "modules"], { cwd: dir, encoding: "utf8", timeout: 5000 });
    record("check_25_ms", performance.now() - start);
    if (checked.error) throw checked.error;
    assert.equal(checked.status, 0, checked.stderr);
    assert.match(checked.stdout + checked.stderr, /25 file\(s\) checked, no errors/);
  }
  const rss = join(dir, "test-rss");
  const started = performance.now();
  const output = execFileSync("/usr/bin/time", ["-f", "%M", "-o", rss, binary, "test", "suites"], {
    cwd: runner, encoding: "utf8", timeout: 10000, stdio: ["ignore", "pipe", "pipe"],
  });
  record("test_50_ms", performance.now() - started);
  const peak = Number(readFileSync(rss, "utf8").trim());
  assert(Number.isSafeInteger(peak) && peak > 0, "missing test peak RSS");
  record("test_50_peak_rss_kib", peak);
  const passed = Array.from(output.matchAll(/^PASS step-(\d+)$/gm), m => Number(m[1]));
  assert.deepEqual(passed.sort((a, b) => a - b), cases, "expected every suite to pass exactly once");

  // Use the same hot loop for both outputs. Do not compare JIT startup.
  const path = join(dir, `step-${crypto.randomUUID()}.ts`);
  writeFileSync(path, code);
  const { step } = await import(path);
  for (let round = 0; round < 12; round++) {
    let value = 0;
    const start = performance.now();
    for (let i = 0; i < 250_000; i++) value = step(value);
    if (round >= 6) record("runtime_250k_ms", performance.now() - start);
    assert.equal(value, 250_000);
  }

  const child = spawn(binary, ["lsp"], { cwd: dir, stdio: ["pipe", "pipe", "inherit"] });
  const rpc = createMessageConnection(child.stdout, child.stdin);
  rpc.listen();
  try {
    await deadline(rpc.sendRequest("initialize", { rootUri: pathToFileURL(dir).href, capabilities: {} }), `${binary} initialize`, 5000);
    await rpc.sendNotification("initialized", {});
    let version = 0;
    for (const text of [source, mixed]) {
      for (let i = 0; i < (text === source ? 32 : 7); i++) {
        const document = { uri, version: ++version };
        const { promise: ready, resolve: publish } = Promise.withResolvers<unknown[]>();
        const subscription = rpc.onNotification("textDocument/publishDiagnostics", params => {
          if (params.uri !== uri || params.version !== version) return;
          subscription.dispose();
          publish(params.diagnostics);
        });
        const start = performance.now();
        if (version === 1) {
          await rpc.sendNotification("textDocument/didOpen", { textDocument: { ...document, languageId, text: text(i) } });
        } else {
          await rpc.sendNotification("textDocument/didChange", { textDocument: document, contentChanges: [{ text: text(i) }] });
        }
        assert.deepEqual(await deadline(ready, `${binary} diagnostics ${uri} v${version}`, 5000), []);
        if (i >= 2) record(text === source ? "warm_edit_ms" : "foreign_edit_ms", performance.now() - start);
        const hoverStart = performance.now();
        const hover = await deadline(rpc.sendRequest("textDocument/hover", {
          textDocument: { uri }, position: { line: text === source ? 0 : 1, character: 12 },
        }), `${binary} hover ${uri} v${version}`, 5000);
        if (i >= 2) record("hover_ms", performance.now() - hoverStart);
        assert.match(JSON.stringify(hover), /number/);
      }
    }
    const status = readFileSync(`/proc/${child.pid}/status`, "utf8");
    record("peak_rss_kib", Number(status.match(/^VmHWM:\s+(\d+)/m)![1]));
    await deadline(rpc.sendRequest("shutdown"), `${binary} shutdown`, 5000);
    await rpc.sendNotification("exit");
  } finally {
    rpc.dispose();
    child.kill();
  }
}

function fixture(path: string, label: string): Fixture {
  const dir = join(root, label);
  const runner = join(root, `${label}-runner`);
  mkdirSync(dir);
  mkdirSync(runner);
  const binary = join(root, label + "-tangi");
  copyFileSync(resolve(path), binary);
  chmodSync(binary, 0o700);
  const version = execFileSync(binary, ["--version"], { encoding: "utf8" });
  const languageId = version.split(" ")[0];
  const extension = languageId === "floe" ? "fl" : "tg";
  const source = /^floe 0\.21\./.test(version)
    ? (n: number) => `export let step(x: number) -> number = { x + ${n} }\n`
    : (n: number) => `export fn step(x: number): number { x + ${n} }\n`;
  writeFileSync(join(dir, "package.json"), '{"type":"module"}');
  writeFileSync(join(dir, "tsconfig.json"), JSON.stringify({
    compilerOptions: { strict: true, target: "es2022", types: [], noEmit: true },
    files: ["identity.ts"],
  }));
  copyFileSync("experiments/tsrs-interop/fixtures/bench/identity.ts", join(dir, "identity.ts"));
  mkdirSync(join(dir, "modules"));
  for (let i = 0; i < 25; i++) writeFileSync(join(dir, `modules/item${i}.${extension}`), source(i));
  writeFileSync(join(runner, "package.json"), '{"type":"module"}');
  mkdirSync(join(runner, "suites"));
  for (const i of cases) {
    writeFileSync(join(runner, `suites/item${i}.${extension}`), source(i) + `test "step-${i}" { assert step(1) == ${i + 1} }\n`);
  }
  return { extension, languageId, source, binary, dir, runner, samples: {} };
}

try {
  const before = fixture(base, "old");
  const after = fixture(candidate, "new");
  for (let round = 0; round < rounds; round++) {
    for (const workload of round % 2 ? [after, before] : [before, after]) await measure(workload);
  }
  for (const result of compare(before.samples, after.samples, rounds)) {
    console.log(JSON.stringify(result));
    for (const failure of result.failures) {
      console.error(`Investigate ${result.key}: ${failure}`);
      process.exitCode = 1;
    }
  }
} finally {
  rmSync(root, { recursive: true, force: true });
}
