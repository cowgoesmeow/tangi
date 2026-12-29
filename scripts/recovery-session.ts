// TANGI=target/ci/tangi bun scripts/recovery-session.ts
// Bounded real-process recovery workload; no throughput or memory pass threshold.
import assert from "node:assert/strict";
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { createMessageConnection } from "vscode-jsonrpc/node";

const binary = resolve(process.env.TANGI ?? "target/ci/tangi");
const rounds = Number(process.env.TANGI_RECOVERY_ROUNDS ?? 24);
assert(Number.isInteger(rounds) && rounds >= 2 && rounds <= 400, "rounds must be 2..400");
const root = mkdtempSync(join(tmpdir(), "tangi-recovery-"));
const cleanRoot = mkdtempSync(join(tmpdir(), "tangi-recovery-clean-"));
const started = performance.now();
const measurements: object[] = [];
const env = { ...process.env, NO_COLOR: "1", TANGI_SERVICE: "" };
const good = (n: number) => `export fn value(): number { ${n} }\n`;
const cases = {
  malformed: "export fn value(): number { @ }\n",
  incomplete: "export fn value(): number {\n",
  nested: `export fn value(): number { ${"(".repeat(128)}1${")".repeat(128)} }\n`,
};
function memory(child: ChildProcess, phase: string) {
  let rssKiB: number | null = null;
  if (process.platform === "linux") rssKiB = Number(readFileSync(`/proc/${child.pid}/status`, "utf8").match(/^VmRSS:\s+(\d+)/m)?.[1]);
  measurements.push({ phase, elapsedMs: performance.now() - started, rssKiB });
}
function run(args: string[], success: boolean, cwd = root) {
  const start = performance.now();
  const result = spawnSync(binary, args, { cwd, env, encoding: "utf8", timeout: 15000 });
  assert.ifError(result.error);
  assert.equal(result.signal, null, `${args}: terminated ${result.signal}`);
  const output = result.stdout + result.stderr;
  assert.doesNotMatch(output, /panicked at|thread ['"].*panicked|stack overflow|fatal runtime error/i);
  assert.equal(result.status, success ? 0 : 1, `${args}: ${output}`);
  if (!success) {
    assert.match(output, /(?:src[/\\])?value\.tg(?::\d+|[^\n]*\n)/);
    assert.match(output, /error|expected|unexpected|nesting limit/i);
  }
  measurements.push({ command: args, elapsedMs: performance.now() - start, status: result.status });
}
async function bounded<T>(promise: Promise<T>) {
  const timeout = Promise.withResolvers<never>();
  const timer = setTimeout(() => timeout.reject(new Error("15s recovery deadline exceeded")), 15000);
  try { return await Promise.race([promise, timeout.promise]); }
  finally { clearTimeout(timer); }
}
async function stop(child: ChildProcess) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = Promise.withResolvers<void>();
  child.once("exit", () => exited.resolve());
  child.kill();
  try { await bounded(exited.promise); } catch (error) { child.kill("SIGKILL"); await exited.promise; throw error; }
}
function tree(dir: string): Record<string, string> {
  const files: Record<string, string> = {};
  function visit(base: string, prefix: string) {
    for (const entry of readdirSync(base, { withFileTypes: true })) {
      const name = prefix + entry.name;
      if (entry.isDirectory()) visit(join(base, entry.name), name + "/");
      else if (/\.(ts|tsx|js|map)$/.test(name)) files[name] = readFileSync(join(base, entry.name), "utf8");
    }
  }
  visit(dir, "");
  return files;
}
try {
  writeFileSync(join(root, "package.json"), '{"type":"module"}');
  mkdirSync(join(root, "src"));
  const file = join(root, "src/value.tg");
  for (const text of Object.values(cases)) {
    for (const command of [["check", "src"], ["fmt", "src/value.tg", "--check"], ["build", "src", "--out-dir", "out"]]) {
      writeFileSync(file, text);
      run(command, false);
      writeFileSync(file, good(1));
      if (command[0] === "fmt") run(["fmt", "src/value.tg"], true);
      run(command, true);
    }
  }
  const lsp = spawn(binary, ["lsp"], { cwd: root, env, stdio: ["pipe", "pipe", "inherit"] });
  const rpc = createMessageConnection(lsp.stdout!, lsp.stdin!);
  rpc.listen();
  try {
    await bounded(rpc.sendRequest("initialize", { rootUri: pathToFileURL(root).href, capabilities: {} }));
    await rpc.sendNotification("initialized", {});
    const uri = pathToFileURL(file).href;
    type Diagnostic = { severity?: number; message: string; range: { start: { line: number; character: number } } };
    let pending: { version: number; resolve: (diagnostics: Diagnostic[]) => void } | undefined;
    rpc.onNotification("textDocument/publishDiagnostics", params => {
      if (params.uri === uri && params.version === pending?.version) { pending.resolve(params.diagnostics); pending = undefined; }
    });
    for (let version = 1; version <= rounds * 2; version++) {
      const invalid = version % 2 === 1;
      const text = invalid ? Object.values(cases)[Math.floor(version / 2) % 3] : good(version);
      const publication = Promise.withResolvers<Diagnostic[]>();
      pending = { version, resolve: publication.resolve };
      const start = performance.now();
      await rpc.sendNotification(version === 1 ? "textDocument/didOpen" : "textDocument/didChange", version === 1
        ? { textDocument: { uri, version, languageId: "tangi", text } }
        : { textDocument: { uri, version }, contentChanges: [{ text }] });
      const diagnostics = await bounded(publication.promise);
      assert.equal(diagnostics.some(d => d.severity === 1), invalid);
      for (const diagnostic of diagnostics) {
        assert(diagnostic.message.trim().length > 0);
        assert(diagnostic.range.start.line >= 0 && diagnostic.range.start.character >= 0);
      }
      measurements.push({ phase: "lsp", version, invalid, elapsedMs: performance.now() - start });
      memory(lsp, `lsp-${version}`);
    }
    await bounded(rpc.sendRequest("shutdown"));
    await rpc.sendNotification("exit");
  } finally { rpc.dispose(); await stop(lsp); }
  writeFileSync(join(root, "src/main.tg"), 'import { value } from "./value"\nexport fn result(): number { value() }\n');
  const watch = spawn(binary, ["watch", "src", "--out-dir", "watch-out"], { cwd: root, env, stdio: ["ignore", "pipe", "pipe"] });
  let output = "";
  let changed: (() => void) | undefined;
  watch.stdout!.on("data", chunk => { output += chunk; changed?.(); });
  watch.stderr!.on("data", chunk => { output += chunk; changed?.(); });
  const waitFor = async (pattern: RegExp) => {
    const ready = Promise.withResolvers<void>();
    const exited = (code: number | null) => ready.reject(new Error(`watch exited ${code}: ${output}`));
    changed = () => {
      if (/panicked at|stack overflow|fatal runtime error/i.test(output)) {
        ready.reject(new Error(`watch crashed: ${output}`));
      } else if (pattern.test(output)) {
        output = "";
        changed = undefined;
        ready.resolve();
      }
    };
    watch.once("exit", exited);
    changed();
    try { await bounded(ready.promise); }
    finally { watch.removeListener("exit", exited); changed = undefined; }
  };
  try {
    await waitFor(/watching/i);
    for (let i = 0; i < rounds; i++) {
      const start = performance.now();
      output = "";
      writeFileSync(file, cases.incomplete);
      await waitFor(/value\.tg:\d+:\d+/);
      output = "";
      writeFileSync(file, good(100 + i));
      await waitFor(/watch build complete/i);
      assert.match(readFileSync(join(root, "watch-out/src/value.ts"), "utf8"), new RegExp(`return ${100 + i}`));
      // Successful syntax/type changes must invalidate the importer without a
      // preceding parse failure clearing watch caches.
      output = "";
      writeFileSync(file, 'export fn value(): string { "changed" }\n');
      await waitFor(/main\.tg:\d+:\d+/);
      output = "";
      writeFileSync(file, good(100 + i));
      await waitFor(/watch build complete/i);
      rmSync(cleanRoot, { recursive: true, force: true });
      // Match the source-to-output layout so relative map paths are identical.
      // A fresh project also rules out cache reuse by the clean control.
      cpSync(join(root, "src"), join(cleanRoot, "src"), { recursive: true });
      copyFileSync(join(root, "package.json"), join(cleanRoot, "package.json"));
      run(["build", "src", "--out-dir", "watch-out"], true, cleanRoot);
      assert.deepEqual(tree(join(root, "watch-out")), tree(join(cleanRoot, "watch-out")));
      measurements.push({ phase: "watch-recovery-parity", round: i, elapsedMs: performance.now() - start });
      memory(watch, `watch-${i}`);
    }
  } finally { await stop(watch); }
  console.log(JSON.stringify({ binary, rounds, platform: process.platform, measurements }, null, 2));
  rmSync(root, { recursive: true, force: true });
  rmSync(cleanRoot, { recursive: true, force: true });
} catch (error) {
  console.error(`Recovery fixture retained: ${root}`);
  console.error(`Clean project retained: ${cleanRoot}`);
  throw error;
}
