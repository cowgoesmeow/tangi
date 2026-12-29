// Local Linux baseline. Setup is excluded; measurements never impose speed thresholds.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { createMessageConnection } from "vscode-jsonrpc/node";
import { createServer } from "vite";

export function summarize(values: number[]) {
  assert(values.length > 0 && values.every(n => Number.isFinite(n) && n >= 0), "invalid samples");
  const sorted = values.toSorted((a, b) => a - b);
  return { samples: values, median: (sorted[Math.floor((sorted.length - 1) / 2)] + sorted[Math.floor(sorted.length / 2)]) / 2, p95: sorted[Math.ceil(sorted.length * .95) - 1] };
}
const step = (n: number) => `export fn step(x: number): number { x + ${n} }\n`;
const source = (n: number) => `${step(n)}test "step" { assert step(1) == ${n + 1} }\n`;
export function setup(root: string, binary: string) {
  writeFileSync(join(root, "package.json"), '{"type":"module"}');
  mkdirSync(join(root, "node_modules/.bin"), { recursive: true });
  symlinkSync(binary, join(root, "node_modules/.bin/tangi"));
  symlinkSync(resolve(import.meta.dir, "../node_modules/vite"), join(root, "node_modules/vite"));
  for (const size of [1, 10, 50]) {
    const dir = join(root, `size-${size}`);
    mkdirSync(dir);
    for (let i = 0; i < size; i++) writeFileSync(join(dir, `file-${i}.tg`), source(i));
  }
  execFileSync(binary, ["add", "vite"], { cwd: root, stdio: "pipe" });
  writeFileSync(join(root, "index.html"), '<script type="module" src="/main.ts"></script>');
  writeFileSync(join(root, "main.ts"), 'import {step} from "./size-1/file-0.tg"; console.log(step(1)); if(import.meta.hot) import.meta.hot.accept();');
}
export function deadline<T>(promise: Promise<T>, operation = "operation", ms = 30_000): Promise<T> {
  const timeout = Promise.withResolvers<never>();
  const timer = setTimeout(() => timeout.reject(new Error(`${operation} exceeded ${ms}ms safety timeout`)), ms);
  return Promise.race([promise, timeout.promise]).finally(() => clearTimeout(timer));
}
async function watchEdits(binary: string, root: string, env: NodeJS.ProcessEnv, dir: string, rounds: number, generate: typeof step, record: (ms: number) => void) {
  const watch = spawn(binary, ["watch", dir, "--out-dir", "watch-out"], { cwd: root, env, stdio: ["ignore", "pipe", "inherit"] });
  let buffer = "";
  let signal: (() => void) | undefined;
  watch.stdout.on("data", chunk => { buffer += chunk; signal?.(); });
  const waitFor = (text: string) => {
    const ready = Promise.withResolvers<void>();
    signal = () => { if (buffer.includes(text)) { signal = undefined; buffer = ""; ready.resolve(); } };
    signal();
    return deadline(ready.promise);
  };
  try {
    await waitFor("watching");
    for (let i = 0; i < rounds; i++) {
      const start = performance.now();
      writeFileSync(join(root, dir, "file-0.tg"), generate(100 + i));
      await waitFor("watch build complete");
      const elapsed = performance.now() - start;
      assert.match(readFileSync(join(root, "watch-out", dir, "file-0.ts"), "utf8"), new RegExp(`\\+ ${100 + i}`));
      record(elapsed);
    }
  } finally {
    if (watch.exitCode === null && watch.signalCode === null) {
      const exited = Promise.withResolvers<void>();
      watch.once("exit", () => exited.resolve());
      watch.kill();
      await deadline(exited.promise);
    }
  }
}

async function main() {
  const binary = resolve(Bun.which(process.env.TANGI ?? "tangi") ?? process.env.TANGI ?? "tangi");
  const rounds = Number(process.env.TANGI_PERF_ROUNDS ?? 5);
  assert(Number.isInteger(rounds) && rounds >= 2 && rounds <= 30, "TANGI_PERF_ROUNDS must be 2..30");
  const root = mkdtempSync(join(tmpdir(), "tangi-baseline-"));
  const samples: Record<string, number[]> = {};
  const record = (key: string, value: number) => (samples[key] ??= []).push(value);
  const env = { ...process.env, PATH: join(root, "node_modules/.bin") + ":" + process.env.PATH };
  const run = (key: string, args: string[]) => {
    const start = performance.now();
    const output = execFileSync("/usr/bin/time", ["-f", "%M", "-o", join(root, "rss"), binary, ...args], { cwd: root, env, encoding: "utf8", timeout: 30000 });
    record(key + "_ms", performance.now() - start);
    record(key + "_peak_rss_kib", Number(readFileSync(join(root, "rss"), "utf8").trim()));
    return output;
  };
  try {
    const version = execFileSync(binary, ["--version"], { encoding: "utf8" }).trim();
    setup(root, binary);
    if (process.argv.includes("--scale")) {
      for (const size of [500, 1000]) {
        const dir = `size-${size}`;
        mkdirSync(join(root, dir));
        writeFileSync(join(root, dir, "file-0.tg"), step(0));
        for (let n = 1; n < size; n++) {
          writeFileSync(join(root, dir, `file-${n}.tg`),
            `import { step } from "./file-0"\nexport fn use${n}(x: number): number { step(x) + ${n} }\n`);
        }
        for (let i = 0; i < rounds; i++) {
          run(`check_${size}`, ["check", dir]);
          const out = `out-${size}-${i}`;
          for (const phase of ["first", "repeat"]) {
            run(`build_${size}_${phase}`, ["build", dir, "--out-dir", out]);
            for (let n = 1; n < size; n++) {
              assert(readFileSync(join(root, out, dir, `file-${n}.ts`), "utf8").includes(`use${n}(`));
            }
          }
        }
        await watchEdits(binary, root, env, dir, rounds, step, ms => record(`watch_${size}_shared_body_ms`, ms));
      }
      report(version);
      return;
    }
    for (const size of [1, 10, 50]) {
      const dir = `size-${size}`;
      // Cold means first process for this fixture; warm means subsequent processes, not a daemon or dropped OS caches.
      run(`check_${size}_cold`, ["check", dir]);
      for (let i = 0; i < rounds; i++) {
        run(`check_${size}_warm`, ["check", dir]);
        // The output path also keys the receipt. Give every pair a fresh one.
        const out = `out-${size}-${i}`;
        for (const phase of ["first", "repeat"]) {
          run(`build_${size}_${phase}`, ["build", dir, "--out-dir", out]);
          for (let file = 0; file < size; file++) {
            assert.match(readFileSync(join(root, out, dir, `file-${file}.ts`), "utf8"), /step/);
          }
        }
        // Legacy summaries include the assertion count; native hosts report each case.
        assert.equal(run(`test_${size}`, ["test", dir]).match(/PASS step(?:: 1 passed)?$/gm)?.length, size);
      }
    }
    const file = join(root, "size-1/file-0.tg");
    await watchEdits(binary, root, env, "size-1", rounds, source, ms => record("watch_single_edit_ms", ms));
    const child = spawn(binary, ["lsp"], { cwd: root, env, stdio: ["pipe", "pipe", "inherit"] });
    const rpc = createMessageConnection(child.stdout, child.stdin);
    rpc.listen();
    try {
      await deadline(rpc.sendRequest("initialize", { rootUri: pathToFileURL(root).href, capabilities: {} }));
      await rpc.sendNotification("initialized", {});
      const uri = pathToFileURL(file).href;
      const other = join(root, "other");
      // A package manifest alone would resolve to the parent's node_modules
      // and put both documents in the same project queue.
      mkdirSync(join(other, "node_modules"), { recursive: true });
      writeFileSync(join(other, "package.json"), "{}");
      const busy = pathToFileURL(join(other, "busy.tg")).href;
      const declarations = Array.from({ length: 300 }, (_, i) => `export const item${i} = ${i}`).join("\n");
      type Diagnostics = { severity?: number }[];
      const awaiting = new Map<string, { version: number; resolve: (value: Diagnostics) => void }>();
      rpc.onNotification("textDocument/publishDiagnostics", params => {
        const request = awaiting.get(params.uri);
        if (request && request.version === params.version) {
          awaiting.delete(params.uri);
          request.resolve(params.diagnostics);
        }
      });
      const publish = async (uri: string, version: number, text: string) => {
        const ready = Promise.withResolvers<Diagnostics>();
        awaiting.set(uri, { version, resolve: ready.resolve });
        await rpc.sendNotification(version === 1 ? "textDocument/didOpen" : "textDocument/didChange", version === 1
          ? { textDocument: { uri, version, languageId: "tangi", text } }
          : { textDocument: { uri, version }, contentChanges: [{ text }] });
        return deadline(ready.promise);
      };
      for (let version = 1; version <= rounds * 8; version++) {
        const invalid = version % 2 === 0;
        const text = invalid ? 'export fn step(x: number): number { "wrong" }\n' : source(version);
        const concurrent = version - rounds * 4;
        // Enqueue the larger project first. Drain both publications before
        // the next pair so superseded edits cannot skew the sample.
        const background = concurrent > 0 ? publish(busy, concurrent, `${declarations}\nexport const edit = ${version}`) : null;
        const start = performance.now();
        const diagnostics = await publish(uri, version, text);
        assert.equal(diagnostics.some(d => d.severity === 1), invalid);
        const key = invalid ? "lsp_error_diagnostics_ms" : "lsp_clear_diagnostics_ms";
        record(background ? "lsp_concurrent_edit_ms" : key, performance.now() - start);
        if (background) assert(!(await background).some(d => d.severity === 1));
      }
      record("lsp_peak_rss_kib", Number(readFileSync(`/proc/${child.pid}/status`, "utf8").match(/^VmHWM:\s+(\d+)/m)![1]));
      await deadline(rpc.sendRequest("shutdown"));
      await rpc.sendNotification("exit");
    } finally { rpc.dispose(); child.kill(); }
    writeFileSync(file, source(0));
    for (let i = 0; i < rounds; i++) {
      const start = performance.now();
      const server = await createServer({ root, server: { port: 0 }, logLevel: "error" });
      let socket: WebSocket | undefined;
      try {
        await server.listen();
        const address = server.httpServer!.address() as { port: number };
        const url = `http://localhost:${address.port}`;
        assert.equal((await fetch(url)).status, 200);
        assert.match((await server.transformRequest("/size-1/file-0.tg"))!.code, /step/);
        record("vite_startup_ms", performance.now() - start);
        socket = new WebSocket(url.replace("http:", "ws:"), "vite-hmr");
        const connected = Promise.withResolvers<void>();
        socket.onmessage = event => { if (JSON.parse(String(event.data)).type === "connected") connected.resolve(); };
        socket.onerror = event => connected.reject(event);
        await deadline(connected.promise);
        // Subscribe the real module graph, then wait for Vite's websocket invalidation.
        await server.transformRequest("/main.ts");
        const update = Promise.withResolvers<void>();
        socket.onmessage = event => { const data = JSON.parse(String(event.data)); if (data.type === "update") update.resolve(); };
        const edit = performance.now();
        writeFileSync(file, source(200 + i));
        await deadline(update.promise);
        assert.match((await server.transformRequest("/size-1/file-0.tg"))!.code, new RegExp(`\\+ ${200 + i}`));
        record("vite_hmr_ms", performance.now() - edit);
      } finally { socket?.close(); await server.close(); }
    }
    report(version);
  } finally { rmSync(root, { recursive: true, force: true }); }
  function report(version: string) {
    record("harness_peak_rss_kib", process.resourceUsage().maxRSS);
    console.log(JSON.stringify({ version, binary, bun: Bun.version, platform: process.platform, arch: process.arch, rounds, methodology: "Sequential same-host runs; setup excluded; first-process cold (OS caches not flushed); subsequent-process warm; wall time includes process startup; GNU time per-process peak RSS; LSP version-matched real error/clear publications; Vite websocket invalidation plus fresh transformed output; no performance thresholds.", results: Object.fromEntries(Object.entries(samples).map(([key, values]) => [key, summarize(values)])) }, null, 2));
  }
}
if (import.meta.main) await main();
