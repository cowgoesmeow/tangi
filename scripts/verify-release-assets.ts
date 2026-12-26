import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, lstatSync } from "node:fs";
import { resolve, join } from "node:path";
import { asset, verifyVsix, verifyCurrentVsix } from "./pack-vsix";

export function verifyReleaseAssets(dir: string) {
  const expected = ["floe-linux-x64.tar.gz", "floe-linux-arm64.tar.gz", "floe-windows-x64.zip", asset].sort();
  assert.deepEqual(readdirSync(dir).sort(), [...expected, "SHA256SUMS"].sort(), "Unexpected or missing release assets");
  const lines = readFileSync(join(dir, "SHA256SUMS"), "utf8").trim().split("\n");
  const names: string[] = [];
  for (const line of lines) {
    const match = /^([a-f0-9]{64})  ([a-zA-Z0-9.\-]+)$/.exec(line);
    assert(match, "Malformed SHA256SUMS entry");
    const [, hash, name] = match;
    assert(expected.includes(name), `Unexpected checksum: ${name}`);
    assert(lstatSync(join(dir, name)).isFile(), `Not a regular asset: ${name}`);
    assert.equal(createHash("sha256").update(readFileSync(join(dir, name))).digest("hex"), hash, `Checksum mismatch: ${name}`);
    names.push(name);
  }
  assert.deepEqual(names.sort(), expected, "Missing or duplicate checksum entries");
  verifyVsix(join(dir, asset));
  for (const name of expected.filter(p => p !== asset)) {
    const zip = name.endsWith(".zip");
    const entries = execFileSync(zip ? "unzip" : "tar", zip ? ["-Z1", join(dir, name)] : ["-tzf", join(dir, name)], { encoding: "utf8" }).trim().split("\n");
    assert.deepEqual(entries.sort(), [zip ? "floe.exe" : "floe", "LICENSE", "THIRD-PARTY-NOTICES"].sort(), `Unexpected archive contents: ${name}`);
    const listing = execFileSync(zip ? "zipinfo" : "tar", zip ? ["-l", join(dir, name)] : ["-tvzf", join(dir, name)], { encoding: "utf8" }).split("\n").filter(line => /^[bcdlps-][rwx-]{9}/.test(line));
    assert.equal(listing.length, 3, `Invalid archive file metadata: ${name}`);
    assert(listing.every(line => line.startsWith("-")), `Non-regular archive entry: ${name}`);
  }
}
if (import.meta.main) {
  verifyReleaseAssets(resolve(Bun.argv[2] ?? "dist/release"));
  await verifyCurrentVsix(join(resolve(Bun.argv[2] ?? "dist/release"), asset));
  console.log("Release asset allowlist and checksums passed");
}
