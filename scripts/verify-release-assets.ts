import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, lstatSync } from "node:fs";
import { resolve, join } from "node:path";
import type { ReleasePins } from "../editors/vscode/src/install";
import { archives, archivePins, asset, release, verifyVsix, verifyCurrentVsix, vsixPins } from "./pack-vsix";
import { authenticate } from "../editors/vscode/src/manifest";
import { inventory } from "./sign-manifest";
import { execFileSync } from "node:child_process";

export function verifyReleaseAssets(dir: string, key?: string) {
  const expected = [...Object.values(archives), asset, "manifest.json"].sort();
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
  const raw = readFileSync(join(dir, "manifest.json"), "utf8");
  assert.deepEqual(authenticate(raw, key), inventory(dir), "Incorrect signed inventory");
  assert.equal(execFileSync("unzip", ["-p", join(dir, asset), "extension/manifest.json"], { encoding: "utf8" }), raw, "VSIX manifest differs");
  const actual = archivePins(dir, true);
  assert.deepEqual(vsixPins(join(dir, asset)), actual, "VSIX installer pins differ from release archives");
}

// The publisher rebuilds the native archives from the tag. A self-consistent
// SHA256SUMS alone cannot prove that the extension will accept that rebuild.
export async function verifyInstallerPins(dir: string, pins: ReleasePins) {
  const actual = archivePins(dir, true);
  const mapping = Object.fromEntries(Object.entries(pins).map(([platform, pin]) => [platform, pin.archive]));
  assert.deepEqual(mapping, archives, "Installer platform mapping mismatch");
  for (const [platform, pin] of Object.entries(pins)) {
    assert.equal(pin.sha256, actual[platform].sha256, `Installer archive mismatch: ${platform}`);
    assert.equal(pin.binarySha256, actual[platform].binarySha256, `Installer binary mismatch: ${platform}`);
  }
}

if (import.meta.main) {
  const dir = resolve(Bun.argv[2] ?? "dist/release");
  verifyReleaseAssets(dir);
  await verifyCurrentVsix(join(dir, asset));
  await verifyInstallerPins(dir, vsixPins(join(dir, asset)));
  console.log("Release asset allowlist and checksums passed");
}
