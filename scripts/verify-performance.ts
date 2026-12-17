// Linux, same host and Cargo profile. Compare two binaries without changing the checkout.
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { createMessageConnection } from "vscode-jsonrpc/node";
import { compare, type Metric, type Samples } from "./performance-budget";

const [base, candidate = "target/ci/floe"] = process.argv.slice(2);
assert(base, "usage: bun run verify:performance <baseline-binary> [candidate-binary]");
const dir = mkdtempSync(join(tmpdir(), "floe-perf-"));
const file = join(dir, "main.fl");
const uri = pathToFileURL(file).href;
const source = (n: number) => `export let step(x: number) -> number = { x + ${n} }\n`;
const mixed = (n: number) => `import trusted { identity } from "./identity"\nexport let step(x: number) -> number = { identity(x) + ${n} }\n`;
const rounds = 6;

async function measure(binary: string, samples: Samples) {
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
    await rpc.sendRequest("initialize", { rootUri: pathToFileURL(dir).href, capabilities: {} });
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
          await rpc.sendNotification("textDocument/didOpen", { textDocument: { ...document, languageId: "floe", text: text(i) } });
        } else {
          await rpc.sendNotification("textDocument/didChange", { textDocument: document, contentChanges: [{ text: text(i) }] });
        }
        assert.deepEqual(await ready, []);
        if (i >= 2) record(text === source ? "warm_edit_ms" : "foreign_edit_ms", performance.now() - start);
        const hoverStart = performance.now();
        const hover = await rpc.sendRequest("textDocument/hover", { textDocument: { uri }, position: { line: text === source ? 0 : 1, character: 12 } });
        if (i >= 2) record("hover_ms", performance.now() - hoverStart);
        assert.match(JSON.stringify(hover), /number/);
      }
    }
    const status = readFileSync(`/proc/${child.pid}/status`, "utf8");
    record("peak_rss_kib", Number(status.match(/^VmHWM:\s+(\d+)/m)![1]));
    await rpc.sendRequest("shutdown");
    await rpc.sendNotification("exit");
  } finally {
    rpc.dispose();
    child.kill();
  }
}

try {
  writeFileSync(join(dir, "package.json"), '{"type":"module"}');
  writeFileSync(join(dir, "tsconfig.json"), JSON.stringify({
    compilerOptions: { strict: true, target: "es2022", types: [], noEmit: true },
    files: ["identity.ts"],
  }));
  copyFileSync("experiments/tsrs-interop/fixtures/bench/identity.ts", join(dir, "identity.ts"));
  mkdirSync(join(dir, "modules"));
  for (let i = 0; i < 25; i++) writeFileSync(join(dir, `modules/item${i}.fl`), source(i));
  const before: Samples = {}, after: Samples = {};
  for (let round = 0; round < rounds; round++) {
    const pair = [[resolve(base), before], [resolve(candidate), after]] as const;
    for (const [binary, samples] of round % 2 ? [...pair].reverse() : pair) await measure(binary, samples);
  }
  for (const result of compare(before, after, rounds)) {
    console.log(JSON.stringify(result));
    for (const failure of result.failures) {
      console.error(`Investigate ${result.key}: ${failure}`);
      process.exitCode = 1;
    }
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}
