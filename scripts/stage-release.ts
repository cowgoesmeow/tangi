// Both directories live on the same filesystem. Only replace a complete, owned set.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, lstatSync, readFileSync, readdirSync, renameSync } from "node:fs";
import { join } from "node:path";

export function stageRelease(source: string, destination: string) {
  if (!existsSync(destination)) return renameSync(source, destination);
  assert(lstatSync(destination).isDirectory(), "Expected a release directory");
  const names = new Set(readdirSync(destination));
  if (names.size) {
    assert(names.delete("SHA256SUMS") && names.size === (names.has("manifest.json") ? 5 : 4), "Preserve unrecognized release files");
    const manifest = join(destination, "SHA256SUMS");
    assert(lstatSync(manifest).isFile());
    for (const line of readFileSync(manifest, "utf8").trimEnd().split("\n")) {
      const entry = /^([a-f0-9]{64})  (manifest\.json|tangi-(?:linux-(?:x64|arm64)\.tar\.gz|windows-x64\.zip|vscode-(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.vsix))$/.exec(line);
      assert(entry && names.delete(entry[2]), "Unknown prior asset");
      const file = join(destination, entry[2]);
      assert(lstatSync(file).isFile());
      assert.equal(createHash("sha256").update(readFileSync(file)).digest("hex"), entry[1], "Modified prior asset");
    }
    assert.equal(names.size, 0, "Unowned files in dist/release");
  }
  const backup = source + ".previous";
  renameSync(destination, backup);
  try { renameSync(source, destination); }
  catch (error) { renameSync(backup, destination); throw error; }
}

if (import.meta.main) stageRelease(Bun.argv[2], Bun.argv[3]);
