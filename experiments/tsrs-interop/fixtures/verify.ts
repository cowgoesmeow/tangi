import { execFileSync } from "node:child_process";
import { resolve } from "node:path";

// Each suite has its own project root, module cache and generated output.
const FLOE = resolve(process.env.FLOE ?? "target/ci/floe");
for (const suite of ["consumers/verify", "language/verify", "react19/verify", "frameworks/verify", "schemas/verify", "packages/verify", "packages/qualification", "packages/real-corpus"]) {
  execFileSync(process.execPath, [resolve(import.meta.dir, `${suite}.ts`)], {
    env: { ...process.env, FLOE }, stdio: "inherit",
  });
}
