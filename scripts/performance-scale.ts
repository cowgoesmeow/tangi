import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export function scaleFixture(root: string, size = 1000, extension = "tg") {
  assert(Number.isSafeInteger(size) && size >= 2);
  mkdirSync(join(root, "src"));
  writeFileSync(join(root, `src/file-0.${extension}`), "export fn step(x: number): number { x + 0 }\n");
  for (let n = 1; n < size; n++) writeFileSync(join(root, `src/file-${n}.${extension}`),
    `import { step } from "./file-0"\nexport fn use${n}(x: number): number { step(x) + ${n} }\n`);
}

export async function sharedWatch(binary: string, root: string, size = 1000, extension = "tg") {
  const dependentFile = new RegExp(`file-[1-9]\\d*\\.${extension}\\b`);
  const child = spawn(binary, ["watch", "src", "--emit", "js", "--out-dir", "watch-out"], { cwd: root, stdio: ["ignore", "pipe", "pipe"] });
  let output = "", errors = "";
  let pending: { marker: string; dependent: boolean; resolve: () => void; reject: (error: Error) => void } | undefined;
  const fail = (error: Error) => pending?.reject(error);
  child.on("error", fail);
  child.on("exit", code => fail(new Error(`watch exited before completion: ${code}\n${errors}`)));
  const signal = () => {
    if (pending && output.includes(pending.marker) && (!pending.dependent || dependentFile.test(errors))) {
      const completion = pending; pending = undefined; output = ""; completion.resolve();
    }
  };
  child.stderr.on("data", chunk => { errors = (errors + chunk.toString()).slice(-(2 ** 20)); signal(); });
  child.stdout.on("data", chunk => { output += chunk.toString(); signal(); });
  async function waitFor(marker: string, edit?: string, dependent = false) {
    if (child.exitCode !== null || child.signalCode !== null) throw new Error(`watch already exited\n${errors}`);
    const completion = Promise.withResolvers<void>();
    pending = { marker, dependent, resolve: () => completion.resolve(), reject: error => completion.reject(error) };
    const timer = setTimeout(() => completion.reject(new Error(`watch timeout waiting for ${marker}\n${errors}`)), 180000);
    if (edit) { output = ""; errors = ""; writeFileSync(join(root, `src/file-0.${extension}`), edit); }
    else if (output.includes(marker)) { pending = undefined; output = ""; completion.resolve(); }
    try { await completion.promise; } finally { clearTimeout(timer); pending = undefined; }
  }
  try {
    await waitFor("watching");
    // Gate on dependent diagnostics, not just recompilation of the edited leaf.
    await waitFor("watch build failed", 'export fn step(x: number): string { "invalid dependency" }\n', true);
    assert.match(errors, dependentFile, "shared signature change must invalidate dependent modules");
    await waitFor("watch build complete", "export fn step(x: number): number { x + 918273 }\n");
    const started = performance.now();
    await waitFor("watch build complete", "export fn step(x: number): number { x + 918274 }\n");
    const elapsed = performance.now() - started;
    for (let n = 1; n < size; n++) assert(readFileSync(join(root, `watch-out/file-${n}.js`), "utf8").includes(`use${n}(`));
    // Execute an emitted dependent to verify the current shared module is linked.
    const answer = execFileSync("node", ["--input-type=module", "-e", `import { use1 } from './watch-out/file-1.js'; console.log(use1(1));`], { cwd: root, encoding: "utf8", timeout: 10000 });
    assert.equal(answer.trim(), "918276");
    return elapsed;
  } finally {
    if (child.exitCode === null && child.signalCode === null) {
      const exited = Promise.withResolvers<void>(); child.once("exit", () => exited.resolve()); child.kill();
      const timer = setTimeout(() => child.kill("SIGKILL"), 5000);
      try { await exited.promise; } finally { clearTimeout(timer); }
    }
  }
}
