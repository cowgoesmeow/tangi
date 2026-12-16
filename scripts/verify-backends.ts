import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const compiler = resolve(process.env.CARGO_TARGET_DIR ?? "target", "x86_64-unknown-linux-gnu/release/floe");
const out = mkdtempSync(join(tmpdir(), "floe-backends-"));
let failures = 0;
try {
  for (const app of ["hono-api", "stream-chat", "todo-app", "store"]) {
    const cwd = join(import.meta.dir, "..", "examples", app);
    for (const backend of ["legacy", "oxc"]) {
      const test = spawnSync(compiler, ["build", "src", "--backend", backend, "--out-dir", join(out, app, backend)],
        { cwd, encoding: "utf8", timeout: 30_000 });
      if (test.error) throw test.error;
      if (test.status === 0) {
        console.log(app, backend, "PASS");
        continue;
      }
      failures++;
      const message = test.stderr.replace(/\x1b\[[0-9;]*m/g, "");
      const stage = /E043|E013/.test(message) ? "resolution" : /E059/.test(message) ? "backend" :
        /E\d{3}|TS\d+/.test(message) ? "checking" : "emission";
      console.error(app, backend, stage, message.trim());
    }
  }
} finally {
  rmSync(out, { recursive: true, force: true });
}
if (failures) process.exitCode = 1;
