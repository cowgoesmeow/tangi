// Small CLI-only comparison; no speed thresholds or network dependencies.
import assert from "node:assert/strict";
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

interface ServiceRequest {
  modules: number;
  resumed: boolean;
}

const size = Number(process.env.FLOE_COMPILER_SIZE ?? 40);
const rounds = Number(process.env.FLOE_COMPILER_ROUNDS ?? 3);
assert(Number.isInteger(size) && size >= 2 && size <= 100);
assert(Number.isInteger(rounds) && rounds >= 2 && rounds <= 10);
const binaries = [process.env.FLOE_BASELINE, process.env.FLOE ?? "target/ci/floe"]
  .filter((binary): binary is string => !!binary).map(binary => resolve(binary));
const results = [];
const base = (value: number) => `export let base(x: number) -> number = { x + ${value} }\n`;
for (const binary of binaries) {
  const root = mkdtempSync(join(tmpdir(), "floe-compiler-perf-"));
  const samples: Record<string, number[]> = {};
  const phases: unknown[] = [];
  const run = (key: string, args: string[], service?: string) => {
    const start = performance.now();
    const result = Bun.spawnSync([binary, ...args], {
      cwd: root, env: { ...process.env, FLOE_SERVICE: service ?? "" },
      stdout: "pipe", stderr: "pipe", timeout: 30000,
    });
    (samples[key] ??= []).push(performance.now() - start);
    assert.equal(result.exitCode, 0, result.stderr.toString());
    return result;
  };
  let worker: ChildProcess | undefined;
  try {
    writeFileSync(join(root, "package.json"), "{}");
    mkdirSync(join(root, "src"));
    writeFileSync(join(root, "src/base.fl"), base(1));
    for (let n = 1; n < size; n++) {
      // Exercise shared ancestor probes as well as a shared dependency.
      mkdirSync(join(root, `src/group-${n}`));
      writeFileSync(join(root, `src/group-${n}/use.fl`),
        `import { base } from "../base"\nexport let use${n}(x: number) -> number = { base(x) + ${n} }\n`);
    }
    for (const command of ["check", "build"]) {
      for (let n = 0; n < rounds; n++) {
        const args = [command, "src", ...(command === "build" ? ["--out-dir", "out"] : []), "--timings=json"];
        const result = run(`${command}_${n === 0 ? "first" : "repeat"}`, args);
        phases.push(...result.stderr.toString().split("\n").filter(line => line.startsWith("{\"command\":")).map(line => JSON.parse(line)));
      }
    }
    const output = join(root, "out/src/base.ts");
    assert.match(readFileSync(output, "utf8"), /x \+ 1/);
    for (let n = 0; n < rounds; n++) {
      writeFileSync(join(root, "src/base.fl"), base(10 + n));
      run("build_body_edit", ["build", "src", "--out-dir", "out"]);
      assert.match(readFileSync(output, "utf8"), new RegExp(`x \\+ ${10 + n}`));
    }
    // A real worker endpoint, never a synthetic protocol or warm-process proxy.
    worker = spawn(binary, ["serve"], { cwd: root, env: { ...process.env, FLOE_SERVICE: "" }, stdio: ["ignore", "pipe", "pipe"] });
    const ready = Promise.withResolvers<string>();
    const timer = setTimeout(() => ready.reject(new Error("service startup timeout")), 10000);
    let text = "";
    worker.once("error", error => { clearTimeout(timer); ready.reject(error); });
    worker.once("exit", code => { clearTimeout(timer); ready.reject(new Error(`service exited: ${code}`)); });
    worker.stdout!.on("data", chunk => {
      text += chunk;
      const match = text.match(/^FLOE_SERVICE=(.+)\n/m);
      if (match) { clearTimeout(timer); ready.resolve(match[1]); }
    });
    const completed = Array.from({ length: rounds + 2 }, () =>
      Promise.withResolvers<ServiceRequest>());
    const serviceRequests: ServiceRequest[] = [];
    let logBuffer = "";
    worker.stderr!.on("data", chunk => {
      logBuffer += chunk;
      const lines = logBuffer.split("\n");
      logBuffer = lines.pop()!;
      for (const line of lines) {
        const match = line.match(/^Served (\d+) module\(s\), resumed package: (true|false)$/);
        if (!match) continue;
        const request = { modules: Number(match[1]), resumed: match[2] === "true" };
        serviceRequests.push(request);
        completed[serviceRequests.length - 1]?.resolve(request);
      }
    });
    const verifyService = async (index: number) => {
      const timeout = setTimeout(() => completed[index].reject(
        new Error(`service request ${index} did not complete; client may have fallen back`)), 10000);
      try {
        const request = await completed[index].promise;
        assert.deepEqual(request, { modules: size, resumed: index !== 0 });
      } finally { clearTimeout(timeout); }
    };
    const service = await ready.promise;
    for (let n = 0; n < rounds; n++) {
      // Remove only this disposable fixture's disk cache, outside the timer.
      rmSync(join(root, ".floe/cache"), { recursive: true, force: true });
      run("check_local_uncached", ["check", "src"]);
      rmSync(join(root, ".floe/cache"), { recursive: true, force: true });
      run(`check_service_${n === 0 ? "first" : "repeat"}`, ["check", "src"], service);
      await verifyService(n);
    }
    writeFileSync(join(root, "src/base.fl"), 'export let base(x: number) -> number = { "wrong" }\n');
    const failure = Bun.spawnSync([binary, "check", "src"], {
      cwd: root, env: { ...process.env, FLOE_SERVICE: service }, stdout: "pipe", stderr: "pipe",
    });
    assert.notEqual(failure.exitCode, 0, "service must observe changed dependency errors");
    assert.match(failure.stderr.toString(), /E\d+|error/i);
    await verifyService(rounds);
    const before = readFileSync(output, "utf8");
    const failedBuild = Bun.spawnSync([binary, "build", "src", "--out-dir", "out"], {
      cwd: root, env: { ...process.env, FLOE_SERVICE: service }, stdout: "pipe", stderr: "pipe",
    });
    assert.notEqual(failedBuild.exitCode, 0);
    assert.equal(readFileSync(output, "utf8"), before, "failed build must preserve output");
    await verifyService(rounds + 1);
    assert.equal(serviceRequests.length, rounds + 2);
    results.push({ binary, version: execFileSync(binary, ["--version"], { encoding: "utf8" }).trim(),
      samples: Object.fromEntries(Object.entries(samples).map(([key, values]) => {
        const sorted = values.toSorted((a, b) => a - b);
        return [key, { ms: values, median_ms: (sorted[Math.floor((sorted.length - 1) / 2)] + sorted[Math.floor(sorted.length / 2)]) / 2 }];
      })), phases, service_requests: serviceRequests });
  } finally {
    if (worker && worker.exitCode === null && worker.signalCode === null) {
      const exited = Promise.withResolvers<void>();
      worker.once("exit", () => exited.resolve());
      worker.kill();
      await exited.promise;
    }
    rmSync(root, { recursive: true, force: true });
  }
}
console.log(JSON.stringify({ size, rounds, methodology: "Sequential same-host wall time including startup; fresh isolated fixture per binary; first/repeat do not flush OS caches; phase timings disable service; service check removes disk check cache; every service sample and failure case requires a completed worker log with the full module count and expected resumed state; log waits excluded from timings; nested directories share one dependency; edited output and failure preservation asserted. CI unoptimized and installed optimized binaries are not directly speed-comparable.", results }, null, 2));
