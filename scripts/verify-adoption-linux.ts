// Staged Linux qualification, never published-download or Kiri evidence.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
assert.equal(process.platform, "linux", "Run on the actual Linux target host");
assert(["x64", "arm64"].includes(process.arch), process.arch);
const [previous, current, previousArchives, candidateArchives] = process.argv.slice(2);
assert(previous && current && previousArchives && candidateArchives, "usage: bun scripts/verify-adoption-linux.ts <previous-version> <candidate-version> <previous-archives> <candidate-archives>");
execFileSync("node", [resolve(import.meta.dir, "verify-native.mjs"), previous, current, "--staged", resolve(previousArchives), resolve(candidateArchives)], { stdio: "inherit" });
