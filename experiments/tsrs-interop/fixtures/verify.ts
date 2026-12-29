import { execFileSync } from "node:child_process";
import { resolve } from "node:path";

// Each suite has its own project root, module cache and generated output.
const TANGI = resolve(process.env.TANGI ?? "target/ci/tangi");
for (const suite of ["consumers/verify", "language/verify", "react19/verify", "frameworks/verify", "schemas/verify", "packages/verify", "packages/qualification", "packages/real-corpus"]) {
  execFileSync(process.execPath, [resolve(import.meta.dir, `${suite}.ts`)], {
    env: { ...process.env, TANGI }, stdio: "inherit",
  });
}
