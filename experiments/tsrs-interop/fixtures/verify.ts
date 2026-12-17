import { execFileSync } from "node:child_process";
import { resolve } from "node:path";

// Each suite has its own project root, module cache and generated output.
const FLOE = resolve(process.env.FLOE ?? "target/ci/floe");
for (const suite of ["consumers", "language", "react19", "frameworks", "schemas"]) {
  execFileSync(process.execPath, [resolve(import.meta.dir, suite, "verify.ts")], {
    env: { ...process.env, FLOE }, stdio: "inherit",
  });
}
