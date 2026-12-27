import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, lstatSync } from "node:fs";
import { resolve, join } from "node:path";
import { bundledVersion, releases } from "../editors/vscode/src/install";
import { asset, release, verifyVsix, verifyCurrentVsix } from "./pack-vsix";

const archives = {
  "linux-x64": "floe-linux-x64.tar.gz",
  "linux-arm64": "floe-linux-arm64.tar.gz",
  "win32-x64": "floe-windows-x64.zip",
};

export function verifyReleaseAssets(dir: string) {
  const expected = [...Object.values(archives), asset].sort();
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

// The publisher rebuilds the native archives from the tag. A self-consistent
// SHA256SUMS alone cannot prove that the extension will accept that rebuild.
export async function verifyInstallerPins(dir: string, pins: typeof releases) {
  const mapping = Object.fromEntries(Object.entries(pins).map(([platform, pin]) => [platform, pin.archive]));
  assert.deepEqual(mapping, archives, "Installer platform mapping mismatch");
  for (const [platform, pin] of Object.entries(pins)) {
    const path = join(dir, pin.archive);
    const archive = createHash("sha256");
    for await (const chunk of Bun.file(path).stream()) archive.update(chunk);
    assert.equal(archive.digest("hex"), pin.sha256, `Installer archive mismatch: ${platform}`);
    const child = Bun.spawn(pin.archive.endsWith(".zip")
      ? ["unzip", "-p", path, "floe.exe"]
      : ["tar", "-xOzf", path, "floe"], { stdout: "pipe" });
    const binary = createHash("sha256");
    for await (const chunk of child.stdout) binary.update(chunk);
    assert.equal(await child.exited, 0, `Cannot extract ${pin.archive}`);
    assert.equal(binary.digest("hex"), pin.binarySha256, `Installer binary mismatch: ${platform}`);
  }
}

if (import.meta.main) {
  const dir = resolve(Bun.argv[2] ?? "dist/release");
  verifyReleaseAssets(dir);
  await verifyCurrentVsix(join(dir, asset));
  assert.equal(bundledVersion, release, "Installer release differs from VSIX manifest");
  await verifyInstallerPins(dir, releases);
  console.log("Release asset allowlist and checksums passed");
}
